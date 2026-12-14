use agentic_delivery_manager::{
    issues::{integrations::DiscoveryRead, *},
    load_factory,
    model::ResolvedFactory,
    runner::{Options, fakes::*, ports::*, records::*},
    triggers::{catalog::*, discovery::*, foreground::*, polling::PollEvent},
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
#[path = "../examples/trigger-runner.rs"]
mod example;
#[path = "support/trigger_foreground_review.rs"]
mod review_regressions;
#[derive(Default)]
struct Reader {
    rows: Mutex<Vec<IssueRef>>,
    error: Mutex<Option<ScanError>>,
    calls: Mutex<usize>,
}
impl DetectionPort for Reader {
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read<'a>(
        &'a self,
        _: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async {
            *self.calls.lock().unwrap() += 1;
            if let Some(error) = *self.error.lock().unwrap() {
                return Err(error);
            }
            Ok(Page {
                items: self.rows.lock().unwrap().clone(),
                continuation: None,
                completeness: Completeness::Complete,
            })
        })
    }
}
struct Executions(FakeExecutor);
impl ExecutionFactory for Executions {
    fn prepare<'a>(&'a self, activation: &'a Activation) -> PortFuture<'a, ExecutionSetup> {
        Box::pin(async move {
            self.0.register_run(activation.header.run.clone());
            Ok(ExecutionSetup {
                executor: Arc::new(self.0.clone()),
                contexts: Arc::new(FakeContexts::default()),
                clock: Arc::new(MonotonicClock::default()),
                options: Options {
                    checkpoint_interval: Duration::from_millis(5),
                    cancellation_grace: Duration::from_secs(2),
                    ..Default::default()
                },
            })
        })
    }
}
fn limits() -> ForegroundLimits {
    let mut value = ForegroundLimits::default();
    value.polling.interval = Duration::from_secs(3600);
    value.polling.max_backoff = Duration::from_secs(7200);
    value.shutdown_deadline = Duration::from_secs(3);
    value
}
fn fixture(body: &str) -> (tempfile::TempDir, Arc<ResolvedFactory>) {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(".adm/workflows")).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow/.adm/project.toml"),
        root.path().join(".adm/project.toml"),
    )
    .unwrap();
    fs::write(root.path().join(".adm/workflows/main.py"), body).unwrap();
    let factory = load_factory(root.path()).unwrap();
    (root, Arc::new(factory))
}
fn issue(factory: &ResolvedFactory) -> IssueRef {
    IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: factory.issue_trackers["github"].scope().unwrap(),
        native: NativeIssueId::Number {
            number: 42,
            api_id: None,
        },
    }
}
const PARTIAL: &str = r#"from adm import workflow,command,human,terminal,route,manual_trigger,issue_trigger,match_all
nodes=[command('first',['fake-first']),human('approval','Continue?',{'go':'Go'}),command('second',['fake-second']),terminal('done','Done','succeeded')]
routes=[route('approval','go','second')]
for outcome in ['exited_zero','exited_nonzero','launch_error']:
    routes.append(route('first',outcome,'approval'))
    routes.append(route('second',outcome,'done'))
workflow('flow','first',nodes,routes,triggers=[manual_trigger('operator'),issue_trigger('ready','github',match_all())])
"#;
async fn wait(
    mut handle: agentic_delivery_manager::runner::Handle,
    predicate: impl Fn(&agentic_delivery_manager::runner::Status) -> bool,
) -> agentic_delivery_manager::runner::Status {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let status = handle.status();
            if predicate(&status) {
                return status;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn real_builder_fake_transport_example_covers_both_trackers_backlog_new_matches_and_reentry()
{
    let report = example::exercise().await.unwrap();
    assert_eq!(report.manual, 1);
    assert_eq!(report.new_matches, 2);
    assert_eq!(report.reentry, 2);
    assert_eq!(report.ignored_restart, 0);
    assert_eq!(report.included_backlog, 4);
    assert_eq!(report.provider_calls, 28);
}
#[tokio::test]
async fn partial_execution_recovery_preserves_human_wait_progress_input_and_administrative_hold() {
    let (root, factory) = fixture(PARTIAL);
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let reads = Arc::new(Reader::default());
    let fake = FakeExecutor::default();
    fake.script(
        "first",
        [Evidence::Completed(Completion::Command { exit: Some(0) })],
    );
    fake.script(
        "second",
        [Evidence::Completed(Completion::Command { exit: Some(0) })],
    );
    let executions = Arc::new(Executions(fake.clone()));
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &runs,
        reads.clone(),
        executions.clone(),
        limits(),
    )
    .await
    .unwrap();
    assert!(controller.step().await.unwrap().accepted.is_empty());
    *reads.rows.lock().unwrap() = vec![issue(&factory)];
    controller.poll_now();
    let accepted = controller.step().await.unwrap().accepted.pop().unwrap();
    let handle = controller.execution(&accepted).unwrap();
    let pending = wait(handle, |s| !s.view.state.questions.is_empty()).await;
    let question = pending
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    let header = pending.view.header.clone();
    assert_eq!(fake.starts().len(), 1);
    controller.shutdown().await.unwrap();
    assert!(matches!(
        Catalog::inspect_runs(&path, &runs, 100)
            .await
            .unwrap()
            .activations[0]
            .recovery,
        RecoveryStatus::Published {
            phase: Phase::Paused,
            administrative_hold: true,
            ..
        }
    ));
    fs::write(
        root.path().join(".adm/workflows/main.py"),
        PARTIAL
            .replace("fake-first", "changed-first")
            .replace("fake-second", "changed-second"),
    )
    .unwrap();
    let factory = Arc::new(load_factory(root.path()).unwrap());
    assert_ne!(factory.fingerprint().unwrap(), header.fingerprint);
    let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut controller = Foreground::start(catalog, factory, &runs, reads, executions, limits())
        .await
        .unwrap();
    let restarted = controller.step().await.unwrap();
    assert!(restarted.accepted.is_empty());
    assert_eq!(
        restarted.started.as_slice(),
        std::slice::from_ref(&accepted)
    );
    let handle = controller.execution(&accepted).unwrap();
    wait(handle.clone(), |s| {
        s.ready && s.view.state.phase == Phase::Paused
    })
    .await;
    assert_eq!(handle.status().view.header, header);
    assert_eq!(fake.starts().len(), 1);
    handle.control(Control::Resume).await.unwrap();
    handle
        .control(Control::Choice(HumanChoice {
            run: header.run.clone(),
            question: question.id.clone(),
            visit: question.visit.clone(),
            choice: "go".into(),
        }))
        .await
        .unwrap();
    wait(handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    controller.step().await.unwrap();
    assert_eq!(
        fake.starts()
            .iter()
            .map(|r| r.node.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert!(
        matches!(&fake.starts()[1].kind, RequestKind::Command { argv } if argv == &["fake-second"])
    );
    controller.shutdown().await.unwrap();
    assert_eq!(
        Catalog::inspect(&path, 100)
            .await
            .unwrap()
            .activations
            .len(),
        1
    );
}
#[tokio::test]
async fn uncertain_execution_stays_attributed_to_the_original_activation_without_retry() {
    let (root, factory) = fixture(PARTIAL);
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let reads = Arc::new(Reader::default());
    let fake = FakeExecutor::default();
    fake.script(
        "first",
        [Evidence::Unknown("fake operation state unknown".into())],
    );
    let executions = Arc::new(Executions(fake.clone()));
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &runs,
        reads.clone(),
        executions.clone(),
        limits(),
    )
    .await
    .unwrap();
    let accepted = controller
        .invoke("flow", "operator", "uncertain", None)
        .await
        .unwrap();
    controller.step().await.unwrap();
    wait(controller.execution(&accepted.id).unwrap(), |s| {
        s.view.state.phase == Phase::ReconciliationRequired
    })
    .await;
    assert!(controller.shutdown().await.is_err());
    assert_eq!(
        Catalog::inspect_runs(&path, &runs, 100)
            .await
            .unwrap()
            .activations[0]
            .recovery,
        RecoveryStatus::Blocked(RecoveryBlock::ReconciliationRequired)
    );
    let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut controller = Foreground::start(catalog, factory, &runs, reads, executions, limits())
        .await
        .unwrap();
    controller.step().await.unwrap();
    let status = wait(controller.execution(&accepted.id).unwrap(), |s| {
        s.view.state.phase == Phase::ReconciliationRequired
    })
    .await;
    assert_eq!(status.view.header.run, accepted.header.run);
    assert_eq!(fake.starts().len(), 1);
    assert!(controller.shutdown().await.is_err());
}
#[tokio::test]
async fn failed_startup_discovery_and_saturation_are_inspectable_without_consuming_matches() {
    let (root, factory) = fixture(PARTIAL);
    let path = root.path().join("catalog");
    let reads = Arc::new(Reader::default());
    *reads.error.lock().unwrap() = Some(ScanError::Incomplete);
    let catalog = Catalog::initialize(
        &path,
        "project",
        "environment",
        CatalogLimits {
            pending: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &root.path().join("runs"),
        reads.clone(),
        Arc::new(Executions(FakeExecutor::default())),
        limits(),
    )
    .await
    .unwrap();
    assert!(matches!(
        controller.step().await.unwrap().poll,
        PollEvent::Degraded {
            reason: ScanError::Incomplete,
            ..
        }
    ));
    let calls = *reads.calls.lock().unwrap();
    let view = Catalog::inspect(&path, 100).await.unwrap();
    assert_eq!(*reads.calls.lock().unwrap(), calls);
    assert!(view.rules[0].observations.is_none());
    assert_eq!(view.rules[0].problem, Some(ScanError::Incomplete));
    assert_eq!(
        view.rules[0].settings.backlog_source,
        SettingSource::Project
    );
    *reads.error.lock().unwrap() = None;
    *reads.rows.lock().unwrap() = vec![issue(&factory)];
    controller.poll_now();
    assert!(
        controller.step().await.unwrap().accepted.is_empty(),
        "initial backlog was not silently treated as a new match"
    );
    let first = controller
        .invoke("flow", "operator", "occupy-capacity", None)
        .await
        .unwrap();
    controller.step().await.unwrap();
    *reads.rows.lock().unwrap() = vec![];
    controller.poll_now();
    controller.step().await.unwrap();
    *reads.rows.lock().unwrap() = vec![issue(&factory)];
    controller.poll_now();
    assert!(matches!(
        controller.step().await.unwrap().poll,
        PollEvent::Degraded {
            reason: ScanError::Limit,
            ..
        }
    ));
    assert_eq!(
        Catalog::inspect(&path, 100)
            .await
            .unwrap()
            .activations
            .len(),
        1
    );
    assert!(controller.execution(&first.id).is_some());
    controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn active_capacity_defers_but_does_not_disqualify_another_execution_for_the_same_issue() {
    let (root, factory) = fixture(PARTIAL);
    let reads = Arc::new(Reader::default());
    let fake = FakeExecutor::default();
    for node in ["first", "second"] {
        fake.script(
            node,
            [
                Evidence::Completed(Completion::Command { exit: Some(0) }),
                Evidence::Completed(Completion::Command { exit: Some(0) }),
            ],
        );
    }
    let path = root.path().join("catalog");
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut bounded = limits();
    bounded.active_runs = 1;
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &root.path().join("runs"),
        reads,
        Arc::new(Executions(fake.clone())),
        bounded,
    )
    .await
    .unwrap();
    let first = controller
        .invoke("flow", "operator", "one", Some(issue(&factory)))
        .await
        .unwrap();
    let second = controller
        .invoke("flow", "operator", "two", Some(issue(&factory)))
        .await
        .unwrap();
    let turn = controller.step().await.unwrap();
    assert_eq!(turn.started.as_slice(), std::slice::from_ref(&first.id));
    assert!(controller.execution(&second.id).is_none());
    for accepted in [&first, &second] {
        let handle = controller.execution(&accepted.id).unwrap();
        let pending = wait(handle.clone(), |s| !s.view.state.questions.is_empty()).await;
        let question = pending.view.state.questions.values().next().unwrap();
        handle
            .control(Control::Choice(HumanChoice {
                run: accepted.header.run.clone(),
                question: question.id.clone(),
                visit: question.visit.clone(),
                choice: "go".into(),
            }))
            .await
            .unwrap();
        wait(handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        controller.step().await.unwrap();
    }
    assert_eq!(fake.starts().len(), 4);
    let view = Catalog::inspect(&path, 100).await.unwrap();
    assert_eq!(view.activations.len(), 2);
    assert!(
        view.activations
            .iter()
            .all(|a| a.phase == ActivationPhase::Finished)
    );
    controller.shutdown().await.unwrap();
}
struct UnsettledRead;
impl DetectionPort for UnsettledRead {
    fn read<'a>(
        &'a self,
        _: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async { Err(ScanError::Uncertain) })
    }
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Err(ScanError::Uncertain) })
    }
}
#[tokio::test]
async fn discovery_uncertainty_prevents_clean_shutdown_even_without_active_workflows() {
    let (root, factory) = fixture(PARTIAL);
    let catalog = Catalog::initialize(
        &root.path().join("catalog"),
        "project",
        "environment",
        CatalogLimits::default(),
    )
    .await
    .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory,
        &root.path().join("runs"),
        Arc::new(UnsettledRead),
        Arc::new(Executions(FakeExecutor::default())),
        limits(),
    )
    .await
    .unwrap();
    assert!(matches!(
        controller.step().await.unwrap().poll,
        PollEvent::Degraded {
            reason: ScanError::Uncertain,
            ..
        }
    ));
    assert!(
        controller
            .shutdown()
            .await
            .unwrap_err()
            .contains("discovery scopes require reconciliation")
    );
}
const BRANCH: &str = r#"from adm import workflow,command,human,terminal,route,manual_trigger
nodes=[human('choose','Which work?',{'initial':'Initial work','subsequent':'Subsequent work'}),command('initial',['fake-initial']),command('subsequent',['fake-subsequent']),terminal('done','Done','succeeded')]
routes=[route('choose','initial','initial'),route('choose','subsequent','subsequent')]
for node in ['initial','subsequent']:
    for outcome in ['exited_zero','exited_nonzero','launch_error']:
        routes.append(route(node,outcome,'done'))
workflow('flow','choose',nodes,routes,triggers=[manual_trigger('operator')])
"#;
#[tokio::test]
async fn author_defined_branches_decide_initial_and_subsequent_work_without_a_special_operation() {
    let (root, _) = fixture(BRANCH);
    fs::write(
        root.path().join(".adm/workflows/followup.py"),
        BRANCH.replace("workflow('flow'", "workflow('followup'"),
    )
    .unwrap();
    let factory = Arc::new(load_factory(root.path()).unwrap());
    let reads = Arc::new(Reader::default());
    let fake = FakeExecutor::default();
    fake.script(
        "initial",
        [Evidence::Completed(Completion::Command { exit: Some(0) })],
    );
    fake.script(
        "subsequent",
        [
            Evidence::Completed(Completion::Command { exit: Some(0) }),
            Evidence::Completed(Completion::Command { exit: Some(0) }),
        ],
    );
    let catalog = Catalog::initialize(
        &root.path().join("catalog"),
        "project",
        "environment",
        CatalogLimits::default(),
    )
    .await
    .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory,
        &root.path().join("runs"),
        reads,
        Arc::new(Executions(fake.clone())),
        limits(),
    )
    .await
    .unwrap();
    for (workflow, choice) in [
        ("flow", "initial"),
        ("flow", "subsequent"),
        ("followup", "subsequent"),
    ] {
        let accepted = controller
            .invoke(workflow, "operator", &format!("{workflow}-{choice}"), None)
            .await
            .unwrap();
        controller.step().await.unwrap();
        let handle = controller.execution(&accepted.id).unwrap();
        let status = wait(handle.clone(), |s| !s.view.state.questions.is_empty()).await;
        let question = status.view.state.questions.values().next().unwrap();
        handle
            .control(Control::Choice(HumanChoice {
                run: accepted.header.run,
                question: question.id.clone(),
                visit: question.visit.clone(),
                choice: choice.into(),
            }))
            .await
            .unwrap();
        wait(handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        controller.step().await.unwrap();
    }
    assert_eq!(
        fake.starts()
            .iter()
            .map(|r| r.node.as_str())
            .collect::<Vec<_>>(),
        ["initial", "subsequent", "subsequent"]
    );
    controller.shutdown().await.unwrap();
}
