use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Limits, SourcedWorkflow, TerminalResult},
    run_store::RunStore,
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, ManualClock},
        issue_execution::*,
        ports::*,
        records::*,
    },
    validation::validate_workflow_in_factory,
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
const TOKEN: &str = "fake-runner-issue-token-0123456789";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new(TOKEN.into())
    }
}
struct FakeIssues {
    calls: AtomicUsize,
    outcome: Option<Outcome>,
}
impl IssueExecutor for FakeIssues {
    fn execute<'a>(
        &'a self,
        request: &'a agentic_delivery_manager::runner::issue_records::PreparedIssueRequest,
        connection: &'a TrackerConnection,
        credential: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(credential.unwrap().expose(), TOKEN);
            let Some(outcome) = self.outcome else {
                return Ok(IssueCallOutcome::Uncertain {
                    reason: format!("response lost; provider echoed {TOKEN}"),
                });
            };
            let (data, error) = if outcome == Outcome::Succeeded {
                (
                    ResultData::Issue(Box::new(IssueRecord {
                        reference: IssueRef {
                            connection: request.request.connection.clone(),
                            provider: connection.provider(),
                            scope: connection.scope().unwrap(),
                            native: NativeIssueId::Number {
                                number: 12,
                                api_id: None,
                            },
                        },
                        title: "Created".into(),
                        description: None,
                        status: NativeStatus {
                            id: None,
                            name: Some("open".into()),
                        },
                        labels: vec![],
                        assignees: vec![],
                        provider_data: BTreeMap::new(),
                    })),
                    None,
                )
            } else {
                (
                    ResultData::None,
                    Some(IssueError {
                        kind: match outcome {
                            Outcome::NotFound => ErrorKind::NotFoundOrInaccessible,
                            Outcome::Unsupported => ErrorKind::Unsupported,
                            Outcome::Conflict => ErrorKind::Conflict,
                            _ => ErrorKind::Permission,
                        },
                        code: Some("fixture".into()),
                        message: format!("definitive fixture rejection; {TOKEN}"),
                    }),
                )
            };
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(IssueResult {
                    schema_version: 1,
                    operation: request.request.action.operation(),
                    outcome,
                    data,
                    error,
                }),
                external_started: true,
            })
        })
    }
}
fn header() -> FrozenRun {
    let mut factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let code = "from adm import workflow, issue, terminal, route\nworkflow('direct','make',[issue('make','primary','create',arguments={'title':'Initial'}),terminal('ok','Created','succeeded'),terminal('error','Rejected','failed')],[route('make','succeeded','ok'),route('make','not_found','error'),route('make','unsupported','error'),route('make','conflict','error'),route('make','failed','error')])";
    let graph = evaluate("direct.py", code, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "direct.py",
        &factory.agents,
        2,
        &factory.issue_trackers,
        &Limits::default(),
    )
    .unwrap();
    factory.workflows.clear();
    factory.workflows.insert(
        "direct".into(),
        SourcedWorkflow {
            source: "direct.py".into(),
            graph,
        },
    );
    factory.sources.insert("direct.py".into(), code.into());
    FrozenRun::new(
        factory,
        "direct",
        RunId::new("issue-runner").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
async fn wait(handle: &mut Handle, predicate: impl Fn(&Status) -> bool) -> Status {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = handle.status();
            assert!(status.problem.is_none(), "{:?}", status.problem);
            if status.ready && predicate(&status) {
                return status;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn issue_only_workflow_dispatches_directly_and_routes_every_definitive_outcome_once() {
    for outcome in [
        Outcome::Succeeded,
        Outcome::NotFound,
        Outcome::Unsupported,
        Outcome::Conflict,
        Outcome::Failed,
    ] {
        let root = tempfile::tempdir().unwrap();
        let h = header();
        let sdk = Arc::new(FakeIssues {
            calls: AtomicUsize::new(0),
            outcome: Some(outcome),
        });
        let mux = Arc::new(
            IssueExecutionMux::new(sdk.clone(), None).with_credentials(Arc::new(Credentials)),
        );
        let store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let (mut handle, task) = Runner::spawn(
            store,
            mux,
            Arc::new(FakeContexts::default()),
            Arc::new(ManualClock::default()),
            Options::default(),
        )
        .unwrap();
        let status = wait(&mut handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        assert_eq!(sdk.calls.load(Ordering::SeqCst), 1);
        assert!(status.view.state.sessions.is_empty());
        assert_eq!(status.view.issues.operations.len(), 1);
        assert_eq!(status.view.issues.results.len(), 1);
        let result = status.view.issues.results.values().next().unwrap();
        assert_eq!(result.receipt.result.outcome, outcome);
        assert!(
            !String::from_utf8(result.bytes().unwrap())
                .unwrap()
                .contains(TOKEN)
        );
        assert_eq!(
            status.view.state.phase,
            Phase::Completed {
                result: if outcome == Outcome::Succeeded {
                    TerminalResult::Succeeded
                } else {
                    TerminalResult::Failed
                }
            }
        );
        let history = RunStore::history(root.path(), &h.run, status.view.state.revision, 0, 100)
            .await
            .unwrap();
        assert_eq!(
            history
                .visits
                .iter()
                .filter(|v| matches!(v.completion, Some(Completion::Issue { .. })))
                .count(),
            1
        );
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
    }
}
#[tokio::test]
async fn missing_credentials_becomes_a_local_rejection_before_any_send_or_native_call() {
    let root = tempfile::tempdir().unwrap();
    let sdk = Arc::new(FakeIssues {
        calls: AtomicUsize::new(0),
        outcome: Some(Outcome::Succeeded),
    });
    let store = RunStore::create(root.path(), header()).await.unwrap();
    let mux = Arc::new(IssueExecutionMux::new(sdk.clone(), None));
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    let status = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    assert_eq!(sdk.calls.load(Ordering::SeqCst), 0);
    assert!(status.view.issues.operations.is_empty());
    let result = status.view.issues.results.values().next().unwrap();
    assert_eq!(
        result.receipt.result.error.as_ref().unwrap().kind,
        ErrorKind::Authentication
    );
    assert!(result.receipt.request_fingerprint.is_none());
    assert!(!result.receipt.origin.external_started());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
}
#[tokio::test]
async fn uncertain_fake_issue_never_routes_retries_or_claims_a_quiescent_pause() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let sdk = Arc::new(FakeIssues {
        calls: AtomicUsize::new(0),
        outcome: None,
    });
    let mux =
        Arc::new(IssueExecutionMux::new(sdk.clone(), None).with_credentials(Arc::new(Credentials)));
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let (mut handle, task) = Runner::spawn(
        store,
        mux.clone(),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    let status = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(sdk.calls.load(Ordering::SeqCst), 1);
    assert!(status.view.issues.results.is_empty());
    assert!(status.view.state.counters.is_empty());
    assert!(
        !status
            .view
            .state
            .uncertain
            .values()
            .any(|reason| reason.contains(TOKEN))
    );
    handle.control(Control::Reconcile).await.unwrap();
    wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(sdk.calls.load(Ordering::SeqCst), 1);
    assert!(handle.shutdown().await.is_err());
    assert!(task.await.unwrap().is_err());
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(sdk.calls.load(Ordering::SeqCst), 1);
    assert!(handle.shutdown().await.is_err());
    assert!(task.await.unwrap().is_err());
}
