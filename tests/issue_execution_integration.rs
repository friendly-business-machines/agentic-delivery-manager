//! Rebase integration: owned native controls and issue journals share one runner.
use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::{
        github::GithubAdapter,
        http::{fake::FakeHttpBackend, *},
        integrations::*,
        *,
    },
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::{CURRENT_STORE_VERSION, RunStore},
    runner::{
        fakes::{FakeContexts, FakeExecutor, ManualClock},
        issue_execution::{IssueCallOutcome, IssueExecutionMux, IssueExecutor},
        issue_records::PreparedIssueRequest,
        ports::*,
        records::*,
        *,
    },
    validation::validate_workflow_in_factory,
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;
struct NoIssueCalls;
impl IssueExecutor for NoIssueCalls {
    fn execute<'a>(
        &'a self,
        _: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async { Err("unexpected issue call".into()) })
    }
}
#[derive(Default)]
struct Captured {
    generation: u64,
    constructed: Vec<&'static str>,
    effects: usize,
}
#[derive(Default)]
struct NativeDelegate(Arc<Mutex<Captured>>);
impl NativeDelegate {
    fn bind(&self, kind: &'static str, control: ExecutionControl) -> ControlFuture {
        let shared = self.0.clone();
        let captured = {
            let mut state = shared.lock().unwrap();
            state.constructed.push(kind);
            state.generation
        };
        Box::pin(async move {
            control.validate()?;
            let mut state = shared.lock().unwrap();
            if state.generation != captured {
                return Err("captured generation is stale".into());
            }
            state.effects += 1;
            Ok(Evidence::Running)
        })
    }
}
impl ExecutionPort for NativeDelegate {
    fn start(&self, r: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        self.bind("start", r.control())
    }
    fn reattach(&self, r: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        self.bind("reattach", r.control())
    }
    fn inspect(&self, c: ExecutionControl) -> ControlFuture {
        self.bind("inspect", c)
    }
    fn suspend(&self, c: ExecutionControl) -> ControlFuture {
        self.bind("suspend", c)
    }
}
fn request() -> DispatchRequest {
    DispatchRequest {
        key: OperationKey {
            run: RunId::new("combined").unwrap(),
            operation: OperationId::new("operation-1").unwrap(),
        },
        visit: VisitId::new("visit-1").unwrap(),
        epoch: 1,
        node: "command".into(),
        context: VisitContext {
            proposal: ProposalId::new("proposal").unwrap(),
            task: None,
        },
        lineage: vec![],
        kind: RequestKind::Command {
            argv: vec!["literal-command-not-executed".into()],
        },
    }
}
#[tokio::test]
async fn issue_mux_preserves_synchronous_native_admission_and_owned_generation_affine_controls() {
    let delegate = Arc::new(NativeDelegate::default());
    let mux = IssueExecutionMux::new(Arc::new(NoIssueCalls), Some(delegate.clone()));
    let r = request();
    let (events, _) = mpsc::channel(1);
    let start = mux.start(r.clone(), events.clone());
    assert_eq!(delegate.0.lock().unwrap().constructed, ["start"]);
    delegate.0.lock().unwrap().generation += 1;
    assert!(start.await.unwrap_err().contains("stale"));
    let attach = mux.reattach(r.clone(), events);
    assert_eq!(
        delegate.0.lock().unwrap().constructed,
        ["start", "reattach"]
    );
    delegate.0.lock().unwrap().generation += 1;
    assert!(attach.await.unwrap_err().contains("stale"));
    let inspect = mux.inspect(r.control());
    assert_eq!(
        delegate.0.lock().unwrap().constructed,
        ["start", "reattach", "inspect"]
    );
    delegate.0.lock().unwrap().generation += 1;
    assert!(inspect.await.unwrap_err().contains("stale"));
    let stop = mux.suspend(r.control());
    assert_eq!(
        delegate.0.lock().unwrap().constructed,
        ["start", "reattach", "inspect", "suspend"]
    );
    delegate.0.lock().unwrap().generation += 1;
    drop(mux);
    assert!(stop.await.unwrap_err().contains("stale"));
    assert_eq!(delegate.0.lock().unwrap().effects, 0);
}
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new("fake-combined-credential-0123456789".into())
    }
}
async fn completed(h: &mut Handle) -> Status {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = h.status();
            assert!(s.problem.is_none(), "{:?}", s.problem);
            if s.ready && matches!(s.view.state.phase, Phase::Completed { .. }) {
                return s;
            }
            h.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn signal_completion_and_issue_receipt_coexist_in_the_same_current_store_and_survive_reopen()
{
    let mut factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let cfg = factory.issue_trackers["primary"].clone();
    let code = "from adm import workflow,command,issue,terminal,route\nworkflow('combined','signal',[command('signal',['literal-not-launched']),issue('inspect','primary','capabilities'),terminal('done','Done','succeeded'),terminal('bad','Bad','failed')],[route('signal','exited_zero','bad'),route('signal','launch_error','bad'),route('signal','exited_nonzero','inspect'),route('inspect','succeeded','done'),route('inspect','not_found','bad'),route('inspect','unsupported','bad'),route('inspect','conflict','bad'),route('inspect','failed','bad')])";
    let graph = evaluate("combined.py", code, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "combined.py",
        &factory.agents,
        2,
        &factory.issue_trackers,
        &Limits::default(),
    )
    .unwrap();
    factory.workflows.clear();
    factory.workflows.insert(
        "combined".into(),
        SourcedWorkflow {
            source: "combined.py".into(),
            graph,
        },
    );
    factory.sources.insert("combined.py".into(), code.into());
    let header = FrozenRun::new(
        factory,
        "combined",
        RunId::new("combined").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    assert_eq!(header.format_version, 2);
    let root = tempfile::tempdir().unwrap();
    let store = RunStore::create(root.path(), header.clone()).await.unwrap();
    assert_eq!(store.view().store_version, CURRENT_STORE_VERSION);
    let closed = store.closed();
    let backend = Arc::new(FakeHttpBackend::default());
    let client = Arc::new(
        HttpClient::with_backend(
            HttpScope::from_connection("primary", &cfg).unwrap(),
            HttpLimits::default(),
            backend.clone(),
        )
        .unwrap(),
    );
    let integrations = TrackerIntegrations::new(
        BTreeMap::from([(
            "primary".into(),
            (
                cfg,
                Arc::new(GithubAdapter::new(client)) as Arc<dyn TrackerAdapter>,
            ),
        )]),
        IntegrationLimits::default(),
    )
    .unwrap();
    let delegate = Arc::new(FakeExecutor::default());
    delegate.script(
        "signal",
        [Evidence::Completed(Completion::CommandSignaled {
            signal: agentic_delivery_manager::decisions::SignalNumber::new(15).unwrap(),
            core_dumped: false,
        })],
    );
    let mux = Arc::new(
        IssueExecutionMux::new(Arc::new(integrations), Some(delegate.clone()))
            .with_credentials(Arc::new(Credentials)),
    );
    let (mut handle, task) = Runner::spawn(
        store,
        mux.clone(),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    let done = completed(&mut handle).await;
    assert_eq!(done.view.issues.results.len(), 1);
    assert!(backend.calls().is_empty());
    assert_eq!(delegate.starts().len(), 1);
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    let inspected = RunStore::inspect(root.path(), &header.run).await.unwrap();
    let history = RunStore::history(root.path(), &header.run, inspected.state.revision, 0, 100)
        .await
        .unwrap();
    assert!(
        history
            .visits
            .iter()
            .any(|v| matches!(v.completion, Some(Completion::CommandSignaled { .. })))
    );
    assert!(
        history
            .visits
            .iter()
            .any(|v| matches!(v.completion, Some(Completion::Issue { .. })))
    );
    assert_eq!(inspected.header, header);
    assert_eq!(inspected.store_version, CURRENT_STORE_VERSION);
    let store = RunStore::open(root.path(), &header.run, "project", "environment")
        .await
        .unwrap();
    let closed = store.closed();
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    completed(&mut handle).await;
    assert_eq!(delegate.starts().len(), 1);
    assert!(backend.calls().is_empty());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
}
