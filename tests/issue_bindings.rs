use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Context, Limits, SourcedWorkflow},
    run_store::RunStore,
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, ManualClock},
        issue_bindings::*,
        issue_execution::*,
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
#[derive(Default)]
struct Bindings {
    values: Mutex<BTreeMap<(Context, Option<TaskId>), IssueRef>>,
    lookups: Mutex<Vec<IssueBindingActivation>>,
}
impl Bindings {
    fn supply(&self, context: Context, task: Option<TaskId>, reference: IssueRef) {
        self.values
            .lock()
            .unwrap()
            .insert((context, task), reference);
    }
}
impl IssueBindingPort for Bindings {
    fn lookup(&self, a: &IssueBindingActivation) -> Result<Option<IssueRef>> {
        self.lookups.lock().unwrap().push(a.clone());
        let task = if a.target_context == Context::Task {
            a.context.task.clone()
        } else {
            None
        };
        Ok(self
            .values
            .lock()
            .unwrap()
            .get(&(a.target_context, task))
            .cloned())
    }
}
#[derive(Default)]
struct Credentials(AtomicUsize);
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Secret::new("fake-binding-credential-12345".into())
    }
}
#[derive(Default)]
struct Sdk {
    requests: Mutex<Vec<PreparedIssueRequest>>,
    gate: Option<Arc<Semaphore>>,
}
fn reference(number: u64) -> IssueRef {
    IssueRef {
        connection: "primary".into(),
        provider: Provider::Github,
        scope: IssueScope::Repository {
            owner: "example".into(),
            repository: "project".into(),
        },
        native: NativeIssueId::Number {
            number,
            api_id: None,
        },
    }
}
fn issue(reference: IssueRef) -> IssueRecord {
    IssueRecord {
        reference,
        title: "Native issue".into(),
        description: None,
        status: NativeStatus {
            id: None,
            name: Some("open".into()),
        },
        labels: vec![],
        assignees: vec![],
        provider_data: BTreeMap::new(),
    }
}
impl IssueExecutor for Sdk {
    fn execute<'a>(
        &'a self,
        p: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(p.clone());
            if let Some(gate) = &self.gate {
                gate.acquire().await.unwrap().forget();
            }
            let data = match &p.request.action {
                IssueAction::List { .. } => ResultData::Issues(Page {
                    items: vec![issue(reference(77))],
                    continuation: None,
                    completeness: Completeness::Complete,
                }),
                action => ResultData::Issue(Box::new(issue(action.target().unwrap().clone()))),
            };
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(IssueResult {
                    schema_version: 1,
                    operation: p.request.action.operation(),
                    outcome: Outcome::Succeeded,
                    data,
                    error: None,
                }),
                external_started: true,
            })
        })
    }
}
fn header(code: &str) -> FrozenRun {
    let mut f = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let source =
        format!("from adm import workflow, issue, terminal, route, fork, join, human\n{code}");
    let graph = evaluate("bindings.py", &source, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "bindings.py",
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
            source: "bindings.py".into(),
            graph,
        },
    );
    f.sources.insert("bindings.py".into(), source);
    FrozenRun::new(
        f,
        id,
        RunId::new("binding-run").unwrap(),
        ProposalId::new("opaque/proposal:not-native-12").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn routes(node: &str, target: &str) -> String {
    Operation::Get
        .outcomes()
        .into_iter()
        .map(|o| format!("route('{node}','{}','{target}')", o.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}
fn single(context: &str) -> FrozenRun {
    header(&format!(
        "workflow('bindings','get',[issue('get','primary','get',target={{'context':'{context}'}},context='{context}'),terminal('done','Done','succeeded')],[{}])",
        routes("get", "done")
    ))
}
struct Fixture {
    root: tempfile::TempDir,
    header: FrozenRun,
    handle: Handle,
    task: JoinHandle<Result<()>>,
    bindings: Arc<Bindings>,
    credentials: Arc<Credentials>,
    contexts: FakeContexts,
    sdk: Arc<Sdk>,
}
impl Fixture {
    async fn start(
        h: FrozenRun,
        bindings: Arc<Bindings>,
        contexts: FakeContexts,
        sdk: Arc<Sdk>,
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let credentials = Arc::new(Credentials::default());
        let mux = Arc::new(
            IssueExecutionMux::new(sdk.clone(), None)
                .with_credentials(credentials.clone())
                .with_bindings(bindings.clone()),
        );
        let store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let (handle, task) = Runner::spawn(
            store,
            mux,
            Arc::new(contexts.clone()),
            Arc::new(ManualClock::default()),
            Options::default(),
        )
        .unwrap();
        Self {
            root,
            header: h,
            handle,
            task,
            bindings,
            credentials,
            contexts,
            sdk,
        }
    }
    async fn wait(&mut self, predicate: impl Fn(&Status) -> bool) -> Status {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let s = self.handle.status();
                assert!(s.problem.is_none(), "{:?}", s.problem);
                if s.ready && predicate(&s) {
                    return s;
                }
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap()
    }
    async fn close(self) {
        self.handle.shutdown().await.unwrap();
        self.task.await.unwrap().unwrap();
    }
}
#[tokio::test]
async fn missing_proposal_binding_waits_without_resolving_credentials_or_allocating_visits() {
    let mut f = Fixture::start(
        single("proposal"),
        Arc::default(),
        FakeContexts::default(),
        Arc::default(),
    )
    .await;
    let before = f
        .wait(|s| matches!(s.view.state.phase, Phase::Waiting))
        .await;
    assert!(before.view.issues.operations.is_empty());
    assert_eq!(f.credentials.0.load(Ordering::SeqCst), 0);
    for _ in 0..3 {
        f.handle.control(Control::Tick).await.unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Waiting))
            .await;
    }
    assert_eq!(
        f.handle.status().view.state.next_sequence,
        before.view.state.next_sequence
    );
    assert!(f.sdk.requests.lock().unwrap().is_empty());
    f.bindings.supply(Context::Proposal, None, reference(99));
    f.handle.control(Control::Tick).await.unwrap();
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    let p = &done
        .view
        .issues
        .operations
        .values()
        .next()
        .unwrap()
        .prepared;
    assert_eq!(p.request.action.target(), Some(&reference(99)));
    assert_eq!(
        p.binding_snapshot.as_ref().unwrap().context.proposal,
        f.header.proposal
    );
    f.close().await;
}
#[tokio::test]
async fn parallel_opaque_task_targets_are_isolated_and_captured_once_per_visit() {
    let h = header(&format!(
        "workflow('bindings','split',[fork('split',['left','right'],'joined'),issue('left','primary','get',target={{'context':'task'}},context='task'),issue('right','primary','get',target={{'context':'task'}},context='task'),join('joined','split','done'),terminal('done','Done','succeeded')],[{},{}])",
        routes("left", "joined"),
        routes("right", "joined")
    ));
    let contexts = FakeContexts::default();
    let bindings = Arc::new(Bindings::default());
    for (node, task, number) in [
        ("left", "opaque/not-native:12", 41),
        ("right", "another-task-not-42", 42),
    ] {
        let task = TaskId::new(task).unwrap();
        contexts.bind(
            node,
            vec![Branch {
                fork: "split".into(),
                entry: node.into(),
            }],
            Some(task.clone()),
        );
        bindings.supply(Context::Task, Some(task), reference(number));
    }
    let gate = Arc::new(Semaphore::new(0));
    let sdk = Arc::new(Sdk {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let mut f = Fixture::start(h, bindings.clone(), contexts, sdk.clone()).await;
    f.wait(|s| s.view.issues.operations.len() == 2).await;
    bindings.values.lock().unwrap().clear();
    gate.add_permits(2);
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    let mut targets: Vec<_> = sdk
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|p| p.request.action.target().unwrap().clone())
        .collect();
    targets.sort_by_key(|r| serde_json::to_string(r).unwrap());
    assert_eq!(targets, vec![reference(41), reference(42)]);
    assert_eq!(done.view.issues.bindings.len(), 2);
    assert_eq!(bindings.lookups.lock().unwrap().len(), 2);
    for r in done.view.issues.operations.values() {
        assert_eq!(
            r.prepared
                .binding_snapshot
                .as_ref()
                .unwrap()
                .issue(Context::Task, "primary"),
            r.prepared.request.action.target()
        );
    }
    f.close().await;
}
#[tokio::test]
async fn query_results_never_select_a_task_or_supply_its_native_binding() {
    let h = header(&format!(
        "workflow('bindings','query',[issue('query','primary','list'),issue('get','primary','get',target={{'context':'task'}},context='task'),terminal('done','Done','succeeded')],[{},route('query','empty','get'),{}])",
        routes("query", "get"),
        routes("get", "done")
    ));
    let mut f = Fixture::start(h, Arc::default(), FakeContexts::default(), Arc::default()).await;
    let waiting = f
        .wait(|s| matches!(s.view.state.phase, Phase::Waiting) && s.view.issues.results.len() == 1)
        .await;
    assert!(
        waiting
            .view
            .state
            .tokens
            .values()
            .next()
            .unwrap()
            .context
            .task
            .is_none()
    );
    assert!(waiting.view.issues.bindings.is_empty());
    assert!(f.bindings.lookups.lock().unwrap().is_empty());
    let task = TaskId::new("explicit-task-not-native-77").unwrap();
    f.contexts.bind("get", vec![], Some(task.clone()));
    f.handle.control(Control::Tick).await.unwrap();
    f.wait(|s| {
        matches!(s.view.state.phase, Phase::Waiting)
            && s.view
                .state
                .tokens
                .values()
                .any(|t| t.context.task.is_some())
    })
    .await;
    assert_eq!(f.sdk.requests.lock().unwrap().len(), 1);
    f.bindings.supply(Context::Task, Some(task), reference(99));
    f.handle.control(Control::Tick).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(
        f.sdk.requests.lock().unwrap()[1].request.action.target(),
        Some(&reference(99))
    );
    f.close().await;
}
#[tokio::test]
async fn historical_capture_remains_valid_when_a_later_node_changes_the_opaque_task() {
    let h = header(&format!(
        "workflow('bindings','get',[issue('get','primary','get',target={{'context':'task'}},context='task'),human('pick','Continue?',{{'go':'Go'}},context='task'),terminal('done','Done','succeeded')],[{},route('pick','go','done')])",
        routes("get", "pick")
    ));
    let contexts = FakeContexts::default();
    let a = TaskId::new("first").unwrap();
    let b = TaskId::new("second").unwrap();
    contexts.bind("get", vec![], Some(a.clone()));
    contexts.bind("pick", vec![], Some(b.clone()));
    let bindings = Arc::new(Bindings::default());
    bindings.supply(Context::Task, Some(a.clone()), reference(12));
    let mut f = Fixture::start(h, bindings, contexts, Arc::default()).await;
    f.wait(|s| !s.view.state.questions.is_empty()).await;
    let view = RunStore::inspect(f.root.path(), &f.header.run)
        .await
        .unwrap();
    assert_eq!(
        view.state.tokens.values().next().unwrap().context.task,
        Some(b)
    );
    assert_eq!(
        view.issues.bindings.values().next().unwrap().context.task,
        Some(a)
    );
    f.handle.shutdown().await.unwrap();
    f.task.await.unwrap().unwrap();
    let store = RunStore::open(f.root.path(), &f.header.run, "project", "environment")
        .await
        .unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn a_foreign_scope_binding_is_a_local_rejection_not_a_tracker_call() {
    let bindings = Arc::new(Bindings::default());
    let mut wrong = reference(12);
    wrong.scope = IssueScope::Repository {
        owner: "elsewhere".into(),
        repository: "foreign".into(),
    };
    bindings.supply(Context::Proposal, None, wrong);
    let mut f = Fixture::start(
        single("proposal"),
        bindings,
        FakeContexts::default(),
        Arc::default(),
    )
    .await;
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert!(f.sdk.requests.lock().unwrap().is_empty());
    assert!(done.view.issues.operations.is_empty());
    assert!(done.view.issues.bindings.is_empty());
    assert_eq!(
        done.view
            .issues
            .results
            .values()
            .next()
            .unwrap()
            .receipt
            .result
            .error
            .as_ref()
            .unwrap()
            .kind,
        ErrorKind::InvalidInput
    );
    f.close().await;
}
