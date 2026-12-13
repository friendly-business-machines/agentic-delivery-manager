use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::RunStore,
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, FakeExecutor, ManualClock},
        issue_execution::*,
        issue_files::*,
        issue_records::*,
        ports::*,
        records::*,
    },
    validation::validate_workflow_in_factory,
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinHandle};
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new("scheduling-fixture-credential-123456".into())
    }
}
struct Sdk {
    calls: Mutex<Vec<PreparedIssueRequest>>,
    execute_gate: Arc<Semaphore>,
    cancel_gate: Arc<Semaphore>,
    cancels: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
}
impl Sdk {
    fn new(execute_permits: usize, cancel_permits: usize) -> Self {
        Self {
            calls: Mutex::default(),
            execute_gate: Arc::new(Semaphore::new(execute_permits)),
            cancel_gate: Arc::new(Semaphore::new(cancel_permits)),
            cancels: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}
struct Active<'a>(&'a AtomicUsize);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl IssueExecutor for Sdk {
    fn execute<'a>(
        &'a self,
        request: &'a PreparedIssueRequest,
        connection: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(request.clone());
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(active, Ordering::SeqCst);
            let _active = Active(&self.active);
            self.execute_gate.acquire().await.unwrap().forget();
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(IssueResult {
                    schema_version: 1,
                    operation: Operation::Create,
                    outcome: Outcome::Succeeded,
                    error: None,
                    data: ResultData::Issue(Box::new(IssueRecord {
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
                }),
                external_started: true,
            })
        })
    }
    fn cancel(&self, _: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.cancels.fetch_add(1, Ordering::SeqCst);
            self.cancel_gate.acquire().await.unwrap().forget();
            Ok(())
        })
    }
}
struct Publisher {
    gate: Arc<Semaphore>,
    calls: AtomicUsize,
}
impl IssueWorkspacePort for Publisher {
    fn read(&self, _: String, _: usize) -> FileFuture<'_, Vec<u8>> {
        Box::pin(async { Err(IssueFileError::NotConfigured) })
    }
    fn publish(&self, a: IssueArtifact) -> FileFuture<'_, String> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.gate.acquire().await.unwrap().forget();
            Ok(a.digest().into())
        })
    }
}
fn frozen(code: &str) -> FrozenRun {
    let mut f = load_factory(Path::new("examples/proposal-factory")).unwrap();
    f.schema_version = 2;
    f.issue_trackers = load_factory(Path::new("examples/issue-workflow"))
        .unwrap()
        .issue_trackers;
    let source =
        format!("from adm import workflow,issue,command,agent,terminal,route,fork,join\n{code}");
    let graph = evaluate("schedule.py", &source, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "schedule.py",
        &f.agents,
        2,
        &f.issue_trackers,
        &Limits::default(),
    )
    .unwrap();
    let id = graph.id.clone();
    f.workflows.clear();
    f.workflows.insert(
        id.clone(),
        SourcedWorkflow {
            source: "schedule.py".into(),
            graph,
        },
    );
    f.sources.insert("schedule.py".into(), source);
    FrozenRun::new(
        f,
        id,
        RunId::new("issue-scheduling").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn routes(source: &str, target: &str) -> String {
    Operation::Create
        .outcomes()
        .iter()
        .map(|o| format!("route('{source}','{}','{target}')", o.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}
fn node(id: &str, artifact: bool) -> String {
    format!(
        "issue('{id}','primary','create',arguments={{'title':'{id}'}}{})",
        if artifact {
            ",result_file='out/{visit}.json'"
        } else {
            ""
        }
    )
}
fn single(runtime: bool) -> FrozenRun {
    frozen(&format!(
        "workflow('schedule','work',[{},terminal('done','Done','succeeded'){}],[{}]{})",
        node("work", false),
        if runtime {
            ",terminal('limit','Limit','blocked')"
        } else {
            ""
        },
        routes("work", "done"),
        if runtime {
            ",max_runtime_seconds=10,on_runtime_limit='limit'"
        } else {
            ""
        }
    ))
}
async fn spin(predicate: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
async fn wait(handle: &mut Handle, predicate: impl Fn(&Status) -> bool) -> Status {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = handle.status();
            assert!(s.problem.is_none(), "{:?}", s.problem);
            if s.ready && predicate(&s) {
                return s;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
struct Fixture {
    root: tempfile::TempDir,
    h: FrozenRun,
    handle: Handle,
    task: JoinHandle<Result<()>>,
    clock: ManualClock,
    legacy: FakeExecutor,
}
impl Fixture {
    async fn start(
        h: FrozenRun,
        capacity: usize,
        sdk: Arc<Sdk>,
        publisher: Option<Arc<Publisher>>,
        grace: Duration,
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let legacy = FakeExecutor::default();
        legacy.register_run(h.run.clone());
        let clock = ManualClock::default();
        let mut mux = IssueExecutionMux::new(sdk.clone(), Some(Arc::new(legacy.clone())))
            .with_credentials(Arc::new(Credentials));
        if let Some(p) = publisher {
            mux = mux.with_workspace(p)
        }
        let store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(mux),
            Arc::new(FakeContexts::default()),
            Arc::new(clock.clone()),
            Options {
                max_in_flight: capacity,
                cancellation_grace: grace,
                ..Default::default()
            },
        )
        .unwrap();
        Self {
            root,
            h,
            handle,
            task,
            clock,
            legacy,
        }
    }
    async fn finish(mut self) {
        wait(&mut self.handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        self.handle.shutdown().await.unwrap();
        self.task.await.unwrap().unwrap();
    }
    async fn unclean(self) {
        let control = self.handle.clone();
        let shutdown = tokio::spawn(async move { control.shutdown().await });
        // Shutdown starts its own cooperative stop grace. Advance the injected
        // monotonic clock only after that request is processed, not wall time.
        spin(|| {
            shutdown.is_finished()
                || self.handle.status().view.state.pause_reason.as_deref()
                    == Some("administrative pause")
        })
        .await;
        self.clock.advance(Duration::from_secs(31)).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(5), shutdown)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        assert!(self.task.await.unwrap().is_err());
        let view = RunStore::inspect(self.root.path(), &self.h.run)
            .await
            .unwrap();
        assert!(!matches!(
            view.state.phase,
            Phase::Paused | Phase::Completed { .. }
        ));
    }
}
#[tokio::test]
async fn mixed_issue_command_and_agent_branches_share_one_global_capacity_bound_without_dropping_work()
 {
    let h = frozen(&format!(
        "workflow('schedule','split',[fork('split',['a','b','cmd','agent'],'joined'),{},{},command('cmd',['never-executed']),agent('agent','developer',['done']),join('joined','split','done'),terminal('done','Done','succeeded')],[{},{},route('cmd','exited_zero','joined'),route('cmd','exited_nonzero','joined'),route('cmd','launch_error','joined'),route('agent','done','joined')])",
        node("a", false),
        node("b", false),
        routes("a", "joined"),
        routes("b", "joined")
    ));
    let sdk = Arc::new(Sdk::new(0, 10));
    let mut f = Fixture::start(h, 2, sdk.clone(), None, Duration::from_secs(30)).await;
    spin(|| sdk.count() == 2).await;
    assert!(f.legacy.starts().is_empty());
    assert_eq!(sdk.peak.load(Ordering::SeqCst), 2);
    sdk.execute_gate.add_permits(1);
    spin(|| f.legacy.starts().len() == 1).await;
    let state = wait(&mut f.handle, |s| {
        s.view
            .state
            .visits
            .values()
            .filter(|v| {
                v.operation.is_some()
                    && matches!(v.status, VisitStatus::Intent | VisitStatus::Running)
            })
            .count()
            == 2
    })
    .await;
    assert_eq!(sdk.active.load(Ordering::SeqCst), 1);
    assert_eq!(state.view.issues.results.len(), 1);
    assert_eq!(f.legacy.starts().len(), 1);
    for index in 0..2 {
        spin(|| f.legacy.starts().len() > index).await;
        let request = f.legacy.starts()[index].clone();
        let completion = match request.kind {
            RequestKind::Command { .. } => Completion::Command { exit: Some(0) },
            RequestKind::Agent { .. } => Completion::Agent {
                outcome: "done".into(),
            },
            RequestKind::Issue { .. } => panic!("issue fell through to ordinary executor"),
        };
        f.legacy.complete(&request.key, completion).await.unwrap();
    }
    assert_eq!(sdk.count(), 2);
    sdk.execute_gate.add_permits(1);
    f.finish().await;
}
#[tokio::test]
async fn a_durable_result_holds_its_capacity_slot_through_pending_artifact_publication() {
    let h = frozen(&format!(
        "workflow('schedule','split',[fork('split',['a','b'],'joined'),{},{},join('joined','split','done'),terminal('done','Done','succeeded')],[{},{}])",
        node("a", true),
        node("b", true),
        routes("a", "joined"),
        routes("b", "joined")
    ));
    let sdk = Arc::new(Sdk::new(2, 10));
    let publisher = Arc::new(Publisher {
        gate: Arc::new(Semaphore::new(0)),
        calls: AtomicUsize::new(0),
    });
    let f = Fixture::start(
        h,
        1,
        sdk.clone(),
        Some(publisher.clone()),
        Duration::from_secs(30),
    )
    .await;
    spin(|| publisher.calls.load(Ordering::SeqCst) == 1).await;
    let first = f.handle.status();
    assert_eq!(sdk.count(), 1);
    assert_eq!(first.view.issues.results.len(), 1);
    assert!(first.view.state.counters.is_empty());
    f.clock.advance(Duration::from_secs(4)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    assert_eq!(
        f.handle.status().view.state.runtime.consumed,
        Duration::from_secs(4)
    );
    assert_eq!(sdk.count(), 1);
    publisher.gate.add_permits(1);
    spin(|| publisher.calls.load(Ordering::SeqCst) == 2).await;
    assert_eq!(sdk.count(), 2);
    publisher.gate.add_permits(1);
    f.finish().await;
}
#[tokio::test]
async fn cancellation_delay_is_charged_and_local_cancellation_never_proves_remote_quiescence() {
    let sdk = Arc::new(Sdk::new(0, 0));
    let mut f = Fixture::start(single(false), 1, sdk.clone(), None, Duration::from_secs(30)).await;
    spin(|| sdk.count() == 1).await;
    let control = f.handle.clone();
    let pause = tokio::spawn(async move { control.control(Control::Pause).await });
    spin(|| sdk.cancels.load(Ordering::SeqCst) == 1).await;
    f.clock.advance(Duration::from_secs(5)).unwrap();
    let during = f.handle.control(Control::Tick).await.unwrap();
    assert_eq!(during.state.runtime.consumed, Duration::from_secs(5));
    assert!(!pause.is_finished());
    assert!(matches!(during.state.phase, Phase::Stopping));
    sdk.cancel_gate.add_permits(1);
    assert!(
        tokio::time::timeout(Duration::from_secs(5), pause)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    let uncertain = wait(&mut f.handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert!(uncertain.view.issues.results.is_empty());
    assert!(!uncertain.view.state.runtime.clock_paused);
    assert_eq!(sdk.count(), 1);
    assert!(f.handle.control(Control::Resume).await.is_err());
    f.unclean().await;
}
#[tokio::test]
async fn expiry_and_a_runtime_handler_cannot_bypass_an_uncertain_issue_or_its_cancellation_delay() {
    let sdk = Arc::new(Sdk::new(0, 0));
    let mut f = Fixture::start(single(true), 1, sdk.clone(), None, Duration::from_secs(30)).await;
    spin(|| sdk.count() == 1).await;
    f.clock.advance(Duration::from_secs(10)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    spin(|| sdk.cancels.load(Ordering::SeqCst) == 1).await;
    f.clock.advance(Duration::from_secs(3)).unwrap();
    let stopping = f.handle.control(Control::Tick).await.unwrap();
    assert_eq!(stopping.state.runtime.consumed, Duration::from_secs(13));
    assert!(stopping.state.runtime.exhausted);
    assert!(!stopping.state.runtime.handler_started);
    sdk.cancel_gate.add_permits(1);
    let uncertain = wait(&mut f.handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert!(!uncertain.view.state.runtime.handler_started);
    assert!(uncertain.view.state.counters.is_empty());
    assert!(uncertain.view.issues.results.is_empty());
    assert_eq!(sdk.count(), 1);
    f.handle.control(Control::Reconcile).await.unwrap();
    wait(&mut f.handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(sdk.count(), 1);
    assert!(!f.handle.status().view.state.runtime.handler_started);
    f.unclean().await;
}
#[tokio::test]
async fn grace_expiry_and_shutdown_do_not_claim_a_clean_stop_when_issue_scope_cancellation_is_stalled()
 {
    let sdk = Arc::new(Sdk::new(0, 0));
    let mut f = Fixture::start(single(false), 1, sdk.clone(), None, Duration::from_secs(2)).await;
    spin(|| sdk.count() == 1).await;
    let control = f.handle.clone();
    let pause = tokio::spawn(async move { control.control(Control::Pause).await });
    spin(|| sdk.cancels.load(Ordering::SeqCst) == 1).await;
    f.clock.advance(Duration::from_secs(3)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), pause)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    let stopped = wait(&mut f.handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(stopped.view.state.runtime.consumed, Duration::from_secs(3));
    assert!(!stopped.view.state.clean_checkpoint);
    assert!(!stopped.view.state.runtime.clock_paused);
    f.unclean().await;
}
