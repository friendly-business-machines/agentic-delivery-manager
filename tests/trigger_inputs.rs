use agentic_delivery_manager::{
    issues::*,
    load_factory,
    run_store::RunStore,
    runner::{
        Options, Runner, fakes::FakeContexts, issue_execution::*,
        issue_records::PreparedIssueRequest, ports::*, records::*,
    },
    triggers::{Backlog, catalog::*, startup::StartupFailures},
};
use std::{
    collections::BTreeSet,
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new("input-fixture-secret".into())
    }
}
#[derive(Default)]
struct Calls(Mutex<Vec<PreparedIssueRequest>>);
impl IssueExecutor for Calls {
    fn execute<'a>(
        &'a self,
        request: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.0.lock().unwrap().push(request.clone());
            let reference = request.request.action.target().unwrap().clone();
            Ok(IssueCallOutcome::Confirmed {
                external_started: true,
                result: Box::new(IssueResult {
                    schema_version: 1,
                    operation: Operation::Get,
                    outcome: Outcome::Succeeded,
                    error: None,
                    data: ResultData::Issue(Box::new(IssueRecord {
                        reference,
                        title: "Explicit read".into(),
                        description: None,
                        status: NativeStatus {
                            id: None,
                            name: Some("open".into()),
                        },
                        labels: vec![],
                        assignees: vec![],
                        provider_data: Default::default(),
                    })),
                }),
            })
        })
    }
}
fn fixture() -> (
    tempfile::TempDir,
    Arc<agentic_delivery_manager::model::ResolvedFactory>,
) {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(".adm/workflows")).unwrap();
    fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/trigger-workflow/.adm/project.toml"),
        root.path().join(".adm/project.toml"),
    )
    .unwrap();
    let code = r#"from adm import workflow, issue, terminal, route, manual_trigger, issue_trigger, starting_issue, match_all
other={'connection':'github','provider':'github','scope':{'kind':'repository','owner':'example','repository':'project'},'native':{'kind':'number','number':99,'api_id':None}}
nodes=[issue('source',operation='get',target=starting_issue()),issue('other',tracker='github',operation='get',target=other),terminal('done','Done','succeeded')]
routes=[]
for outcome in ['succeeded','not_found','unsupported','conflict','failed']:
    routes.append(route('source',outcome,'other'))
    routes.append(route('other',outcome,'done'))
workflow('flow','source',nodes,routes,triggers=[manual_trigger('operator'),issue_trigger('git','github',match_all()),issue_trigger('lin','linear',match_all())])
"#;
    fs::write(root.path().join(".adm/workflows/main.py"), code).unwrap();
    let mut factory = load_factory(root.path()).unwrap();
    factory.trigger_defaults.backlog = Some(Backlog::Include);
    (root, Arc::new(factory))
}
fn reference(
    factory: &agentic_delivery_manager::model::ResolvedFactory,
    connection: &str,
) -> IssueRef {
    let config = &factory.issue_trackers[connection];
    IssueRef {
        connection: connection.into(),
        provider: config.provider(),
        scope: config.scope().unwrap(),
        native: if connection == "linear" {
            NativeIssueId::Linear {
                id: "00000000-0000-4000-8000-000000000042".into(),
                identifier: Some("EX-42".into()),
            }
        } else {
            NativeIssueId::Number {
                number: 42,
                api_id: None,
            }
        },
    }
}
#[tokio::test]
async fn explicit_starting_issue_selection_preserves_either_tracker_without_business_role_inference()
 {
    for (connection, trigger) in [("github", "git"), ("linear", "lin")] {
        let (root, factory) = fixture();
        let expected = reference(&factory, connection);
        let catalog = Catalog::initialize(
            &root.path().join("catalog"),
            "project",
            "environment",
            CatalogLimits::default(),
        )
        .await
        .unwrap();
        let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
        let accepted = catalog
            .observe(
                epoch,
                factory,
                "flow".into(),
                trigger.into(),
                BTreeSet::from([expected.clone()]),
            )
            .await
            .unwrap()
            .pop()
            .unwrap();
        let runs = root.path().join("runs");
        let store = catalog
            .prepare_run(&accepted.id, &runs, &StartupFailures::default())
            .await
            .unwrap();
        let calls = Arc::new(Calls::default());
        let executor = Arc::new(
            IssueExecutionMux::new(calls.clone(), None).with_credentials(Arc::new(Credentials)),
        );
        let (mut handle, task) = Runner::spawn(
            store,
            executor,
            Arc::new(FakeContexts::default()),
            Arc::new(MonotonicClock::default()),
            Options::default(),
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !matches!(handle.status().view.state.phase, Phase::Completed { .. }) {
                handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        let requests = calls.0.lock().unwrap().clone();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].request.connection, connection);
        assert_eq!(
            requests[0].request.action.target(),
            accepted.starting().origin.issue()
        );
        assert_eq!(requests[1].request.connection, "github");
        assert_ne!(
            requests[1].request.action.target(),
            requests[0].request.action.target()
        );
        assert!(requests.iter().all(|r| r.binding_snapshot.is_none()));
        drop(requests);
        let view = RunStore::inspect(&runs, &accepted.header.run)
            .await
            .unwrap();
        assert!(view.issues.bindings.is_empty());
        assert!(view.state.tokens.values().all(|t| t.context.task.is_none()));
        assert_ne!(view.header.proposal.as_str(), "42");
        catalog.close().await.unwrap();
    }
}
#[tokio::test]
async fn manual_start_without_required_issue_input_waits_without_guessing_or_calling_a_provider() {
    let (root, factory) = fixture();
    let catalog = Catalog::initialize(
        &root.path().join("catalog"),
        "project",
        "environment",
        CatalogLimits::default(),
    )
    .await
    .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = catalog
        .invoke(
            epoch,
            factory,
            "flow".into(),
            "operator".into(),
            "manual-no-issue".into(),
            None,
        )
        .await
        .unwrap();
    let store = catalog
        .prepare_run(
            &accepted.id,
            &root.path().join("runs"),
            &StartupFailures::default(),
        )
        .await
        .unwrap();
    let calls = Arc::new(Calls::default());
    let executor = Arc::new(
        IssueExecutionMux::new(calls.clone(), None).with_credentials(Arc::new(Credentials)),
    );
    let (mut handle, task) = Runner::spawn(
        store,
        executor,
        Arc::new(FakeContexts::default()),
        Arc::new(MonotonicClock::default()),
        Options::default(),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if handle
                .status()
                .view
                .state
                .tokens
                .values()
                .any(|t| t.position == TokenPosition::NeedsContext)
            {
                break;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(calls.0.lock().unwrap().is_empty());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    catalog.close().await.unwrap();
}
