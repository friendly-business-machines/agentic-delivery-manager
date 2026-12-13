use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::{CommitFault, FailureInjector, RunStore},
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, ManualClock},
        issue_execution::*,
        issue_files::*,
        issue_records::*,
        issue_results::*,
        ports::*,
        records::*,
    },
    validation::validate_workflow_in_factory,
};
use cap_std::{ambient_authority, fs::Dir};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinHandle};
const TOKEN: &str = "artifact-credential-0123456789012345";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new(TOKEN.into())
    }
}
#[derive(Default)]
struct Sdk(
    AtomicUsize,
    Mutex<BTreeMap<OperationKey, (PreparedIssueRequest, IssueResult)>>,
);
fn response() -> IssueResult {
    IssueResult {
        schema_version: 1,
        operation: Operation::Create,
        outcome: Outcome::Succeeded,
        error: None,
        data: ResultData::Issue(Box::new(IssueRecord {
            reference: IssueRef {
                connection: "primary".into(),
                provider: Provider::Github,
                scope: IssueScope::Repository {
                    owner: "example".into(),
                    repository: "project".into(),
                },
                native: NativeIssueId::Number {
                    number: 12,
                    api_id: Some("1200".into()),
                },
            },
            title: format!("Created; provider echoed {TOKEN}"),
            description: None,
            status: NativeStatus {
                id: None,
                name: Some("open".into()),
            },
            labels: vec![],
            assignees: vec![],
            provider_data: BTreeMap::new(),
        })),
    }
}
impl IssueExecutor for Sdk {
    fn execute<'a>(
        &'a self,
        request: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        credential: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            assert_eq!(credential.unwrap().expose(), TOKEN);
            self.0.fetch_add(1, Ordering::SeqCst);
            let mut result = response();
            if request.request.action.operation() == Operation::List {
                let ResultData::Issue(issue) = result.data else {
                    unreachable!()
                };
                result.operation = Operation::List;
                result.data = ResultData::Issues(Page {
                    items: vec![*issue],
                    continuation: None,
                    completeness: Completeness::Complete,
                });
            }
            self.1.lock().unwrap().insert(
                OperationKey {
                    run: request.run.clone(),
                    operation: request.operation.clone(),
                },
                (request.clone(), result.clone()),
            );
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(result),
                external_started: true,
            })
        })
    }
}
struct Agent {
    calls: AtomicUsize,
    root: PathBuf,
    state: PathBuf,
    run: RunId,
}
impl ExecutionPort for Agent {
    fn start(
        &self,
        request: DispatchRequest,
        _: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            assert!(matches!(request.kind, RequestKind::Agent { .. }));
            assert!(!format!("{request:?}").contains(TOKEN));
            let view = RunStore::inspect(&self.state, &self.run).await.unwrap();
            let record = view.issues.results.values().next().unwrap();
            let artifact = record.artifact.as_ref().unwrap();
            assert!(matches!(
                artifact.publication,
                IssuePublication::Published { .. }
            ));
            assert_eq!(
                std::fs::read(self.root.join(&artifact.path)).unwrap(),
                record.bytes().unwrap()
            );
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Evidence::Completed(Completion::Agent {
                outcome: "done".into(),
            }))
        })
    }
    fn inspect(&self, _: ExecutionControl) -> ControlFuture {
        Box::pin(async { Ok(Evidence::Unknown("no retained agent evidence".into())) })
    }
    fn reattach(
        &self,
        r: DispatchRequest,
        e: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.start(r, e)
    }
    fn suspend(&self, _: ExecutionControl) -> ControlFuture {
        Box::pin(async { Ok(Evidence::Unknown("no active fixture agent scope".into())) })
    }
}
struct Publisher {
    inner: Arc<DirectoryWorkspace>,
    state: PathBuf,
    run: RunId,
    calls: AtomicUsize,
    gate: Option<Arc<Semaphore>>,
    mode: u8,
    captured: Mutex<Option<IssueArtifact>>,
}
impl IssueWorkspacePort for Publisher {
    fn read(&self, path: String, limit: usize) -> FileFuture<'_, Vec<u8>> {
        self.inner.read(path, limit)
    }
    fn publish(&self, artifact: IssueArtifact) -> FileFuture<'_, String> {
        Box::pin(async move {
            let view = RunStore::inspect(&self.state, &self.run).await.unwrap();
            let result = view.issues.results.values().next().unwrap();
            assert_eq!(result.bytes().unwrap(), artifact.bytes());
            assert_eq!(result.fingerprint().unwrap(), artifact.digest());
            *self.captured.lock().unwrap() = Some(artifact.clone());
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(gate) = &self.gate {
                gate.acquire().await.unwrap().forget();
            }
            if self.mode == 1 {
                return Err(IssueFileError::Unavailable);
            }
            if self.mode == 3 {
                return Ok("wrong-digest".into());
            }
            let digest = self.inner.publish(artifact).await?;
            if self.mode == 2 {
                Err(IssueFileError::Publication)
            } else {
                Ok(digest)
            }
        })
    }
}
fn header(run: &str) -> FrozenRun {
    let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
    factory.schema_version = 2;
    factory.issue_trackers = load_factory(Path::new("examples/issue-workflow"))
        .unwrap()
        .issue_trackers;
    let source = "from adm import workflow,issue,agent,terminal,route\nworkflow('artifacts','create',[issue('create','primary','create',arguments={'title':'Initial'},result_file='out/{run}/{token}/{visit}.json'),agent('read','developer',['done']),terminal('done','Done','succeeded'),terminal('error','Rejected','failed')],[route('create','succeeded','read',max_traversals=1),route('create','not_found','error'),route('create','unsupported','error'),route('create','conflict','error'),route('create','failed','error'),route('read','done','done')])";
    let graph = evaluate("artifacts.py", source, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "artifacts.py",
        &factory.agents,
        2,
        &factory.issue_trackers,
        &Limits::default(),
    )
    .unwrap();
    factory.workflows.clear();
    factory.workflows.insert(
        "artifacts".into(),
        SourcedWorkflow {
            source: "artifacts.py".into(),
            graph,
        },
    );
    factory.sources.insert("artifacts.py".into(), source.into());
    FrozenRun::new(
        factory,
        "artifacts",
        RunId::new(run).unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
async fn wait(handle: &mut Handle, predicate: impl Fn(&Status) -> bool) -> Status {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let s = handle.status();
            if predicate(&s) {
                return s;
            }
            assert!(s.problem.is_none(), "{:?}", s.problem);
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
struct Fixture {
    files: tempfile::TempDir,
    state: tempfile::TempDir,
    h: FrozenRun,
    sdk: Arc<Sdk>,
    agent: Arc<Agent>,
    directory: Arc<DirectoryWorkspace>,
}
impl Fixture {
    fn new(run: &str) -> Self {
        let files = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let h = header(run);
        let agent = Arc::new(Agent {
            calls: AtomicUsize::new(0),
            root: files.path().into(),
            state: state.path().into(),
            run: h.run.clone(),
        });
        let directory = Arc::new(
            DirectoryWorkspace::new(
                Dir::open_ambient_dir(files.path(), ambient_authority()).unwrap(),
                2,
            )
            .unwrap(),
        );
        Self {
            files,
            state,
            h,
            sdk: Arc::default(),
            agent,
            directory,
        }
    }
    fn publisher(&self, mode: u8, gate: Option<Arc<Semaphore>>) -> Arc<Publisher> {
        Arc::new(Publisher {
            inner: self.directory.clone(),
            state: self.state.path().into(),
            run: self.h.run.clone(),
            calls: AtomicUsize::new(0),
            gate,
            mode,
            captured: Mutex::new(None),
        })
    }
    async fn start(
        &self,
        existing: bool,
        port: Arc<dyn IssueWorkspacePort>,
        fault: Option<(&str, CommitFault)>,
    ) -> (Handle, JoinHandle<Result<()>>, FailureInjector) {
        let store = if existing {
            RunStore::open(self.state.path(), &self.h.run, "project", "environment")
                .await
                .unwrap()
        } else {
            RunStore::create(self.state.path(), self.h.clone())
                .await
                .unwrap()
        };
        let faults = store.failure_injector();
        if let Some((kind, fault)) = fault {
            faults.next_transition(kind, fault);
        }
        let mux = Arc::new(
            IssueExecutionMux::new(self.sdk.clone(), Some(self.agent.clone()))
                .with_credentials(Arc::new(Credentials))
                .with_workspace(port),
        );
        let (handle, task) = Runner::spawn(
            store,
            mux,
            Arc::new(FakeContexts::default()),
            Arc::new(ManualClock::default()),
            Options::default(),
        )
        .unwrap();
        (handle, task, faults)
    }
    async fn failed(&self, handle: Handle, task: JoinHandle<Result<()>>) {
        assert!(handle.shutdown().await.is_err());
        assert!(task.await.unwrap().is_err());
    }
    async fn finish(&self, mut handle: Handle, task: JoinHandle<Result<()>>) -> Status {
        let done = wait(&mut handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        assert!(done.problem.is_none());
        assert_eq!(self.sdk.0.load(Ordering::SeqCst), 1);
        assert_eq!(self.agent.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            done.view
                .state
                .counters
                .iter()
                .map(|c| c.count)
                .sum::<u64>(),
            1
        );
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        done
    }
}
#[tokio::test]
async fn durable_receipt_and_exact_visit_artifact_precede_agent_dispatch_and_do_not_transfer_credentials()
 {
    let f = Fixture::new("run/../{visit}/✓");
    let gate = Arc::new(Semaphore::new(0));
    let port = f.publisher(0, Some(gate.clone()));
    let (mut handle, task, _) = f.start(false, port.clone(), None).await;
    wait(&mut handle, |s| s.view.issues.results.len() == 1).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while port.calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let before = RunStore::inspect(f.state.path(), &f.h.run).await.unwrap();
    let record = before.issues.results.values().next().unwrap();
    assert!(matches!(
        record.artifact.as_ref().unwrap().publication,
        IssuePublication::Pending
    ));
    assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
    assert!(before.state.counters.is_empty());
    assert!(
        !f.files
            .path()
            .join(&record.artifact.as_ref().unwrap().path)
            .exists()
    );
    gate.add_permits(1);
    let done = f.finish(handle, task).await;
    let record = done.view.issues.results.values().next().unwrap();
    let bytes =
        std::fs::read(f.files.path().join(&record.artifact.as_ref().unwrap().path)).unwrap();
    assert_eq!(bytes, record.bytes().unwrap());
    assert!(!String::from_utf8(bytes).unwrap().contains(TOKEN));
    assert!(record.artifact.as_ref().unwrap().path.contains("%2F"));
}
#[tokio::test]
async fn a_query_receipt_is_published_before_its_agent_successor_starts() {
    let mut f = Fixture::new("query-artifact");
    let factory = Arc::make_mut(&mut f.h.factory);
    let graph = &mut factory.workflows.get_mut("artifacts").unwrap().graph;
    let agentic_delivery_manager::model::Node::Issue {
        operation,
        arguments,
        ..
    } = &mut graph.nodes[0]
    else {
        panic!()
    };
    *operation = Operation::List;
    *arguments = None;
    graph.routes.push(agentic_delivery_manager::model::Route {
        source: "create".into(),
        outcome: "empty".into(),
        target: "error".into(),
        max_traversals: None,
        limit_scope: None,
        on_limit: None,
    });
    f.h.fingerprint = f.h.factory.fingerprint().unwrap();
    f.h.validate().unwrap();
    let (handle, task, _) = f.start(false, f.directory.clone(), None).await;
    let done = f.finish(handle, task).await;
    assert_eq!(
        done.view
            .issues
            .results
            .values()
            .next()
            .unwrap()
            .receipt
            .result
            .operation,
        Operation::List
    );
}
#[tokio::test]
async fn publication_failure_or_lost_filesystem_ack_preserves_create_result_and_replays_only_local_work()
 {
    for mode in [1, 2, 3] {
        let f = Fixture::new("publication-recovery");
        let port = f.publisher(mode, None);
        let (mut handle, task, _) = f.start(false, port.clone(), None).await;
        wait(&mut handle, |s| s.problem.is_some()).await;
        let view = RunStore::inspect(f.state.path(), &f.h.run).await.unwrap();
        let record = view.issues.results.values().next().unwrap();
        assert_eq!(record.receipt.result.outcome, Outcome::Succeeded);
        assert!(view.state.uncertain.is_empty());
        assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
        assert_eq!(f.sdk.0.load(Ordering::SeqCst), 1);
        assert!(matches!(
            record.artifact.as_ref().unwrap().publication,
            IssuePublication::Pending
        ));
        assert_eq!(
            f.files
                .path()
                .join(&record.artifact.as_ref().unwrap().path)
                .exists(),
            mode == 2
        );
        f.failed(handle, task).await;
        let (handle, task, _) = f.start(true, f.directory.clone(), None).await;
        let done = f.finish(handle, task).await;
        assert_eq!(
            done.view.issues.results.values().next().unwrap().receipt,
            record.receipt
        );
    }
}
#[tokio::test]
async fn result_publication_and_completion_commit_faults_never_repeat_create_or_advance_twice() {
    for (kind, fault) in [
        ("issue_result_recorded", CommitFault::AfterCommit),
        ("issue_artifact_published", CommitFault::Before),
        ("issue_artifact_published", CommitFault::During),
        ("issue_artifact_published", CommitFault::AfterCommit),
        ("completion", CommitFault::Before),
        ("completion", CommitFault::During),
        ("completion", CommitFault::AfterCommit),
    ] {
        let f = Fixture::new("commit-recovery");
        let (mut handle, task, _) = f
            .start(false, f.directory.clone(), Some((kind, fault)))
            .await;
        wait(&mut handle, |s| s.problem.is_some()).await;
        assert_eq!(f.sdk.0.load(Ordering::SeqCst), 1);
        assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
        f.failed(handle, task).await;
        let view = RunStore::inspect(f.state.path(), &f.h.run).await.unwrap();
        let receipt = view.issues.results.values().next().unwrap().receipt.clone();
        let (handle, task, _) = f.start(true, f.directory.clone(), None).await;
        let done = f.finish(handle, task).await;
        assert_eq!(
            done.view.issues.results.values().next().unwrap().receipt,
            receipt
        );
        let history = RunStore::history(f.state.path(), &f.h.run, done.view.state.revision, 0, 100)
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
    }
}
#[tokio::test]
async fn existing_artifacts_and_reservations_require_exact_identity_and_digest_without_overwrite() {
    let f = Fixture::new("collision");
    let port = f.publisher(1, None);
    let (mut handle, task, _) = f.start(false, port.clone(), None).await;
    wait(&mut handle, |s| s.problem.is_some()).await;
    f.failed(handle, task).await;
    let record = RunStore::inspect(f.state.path(), &f.h.run)
        .await
        .unwrap()
        .issues
        .results
        .values()
        .next()
        .unwrap()
        .clone();
    let artifact = IssueArtifact::from_record(&record).unwrap();
    let destination = f.files.path().join(artifact.path());
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::fs::write(&destination, b"foreign contents").unwrap();
    assert_eq!(
        f.directory.publish(artifact.clone()).await.unwrap_err(),
        IssueFileError::Collision
    );
    assert_eq!(std::fs::read(&destination).unwrap(), b"foreign contents");
    std::fs::remove_file(&destination).unwrap();
    let reservation = destination
        .parent()
        .unwrap()
        .join(artifact.reservation_name());
    std::fs::write(&reservation, b"foreign reservation").unwrap();
    assert_eq!(
        f.directory.publish(artifact.clone()).await.unwrap_err(),
        IssueFileError::Collision
    );
    assert!(!destination.exists());
    std::fs::remove_file(&reservation).unwrap();
    let digest = f.directory.publish(artifact.clone()).await.unwrap();
    assert_eq!(f.directory.publish(artifact.clone()).await.unwrap(), digest);
    let mut other = record.clone();
    other.receipt.operation = OperationId::new("operation-999").unwrap();
    assert_eq!(
        f.directory
            .publish(IssueArtifact::from_record(&other).unwrap())
            .await
            .unwrap_err(),
        IssueFileError::Collision
    );
    let mut changed = record.clone();
    changed.receipt.result = CredentialRedactor::new([])
        .result(&response())
        .unwrap()
        .into_result();
    assert_eq!(
        f.directory
            .publish(IssueArtifact::from_record(&changed).unwrap())
            .await
            .unwrap_err(),
        IssueFileError::Collision
    );
    assert_eq!(std::fs::read(&destination).unwrap(), artifact.bytes());
}
#[cfg(unix)]
#[tokio::test]
async fn publication_refuses_ancestor_destination_and_reservation_symlinks_without_outside_writes()
{
    use std::os::unix::fs::symlink;
    let f = Fixture::new("symlinks");
    let (mut handle, task, _) = f.start(false, f.publisher(1, None), None).await;
    wait(&mut handle, |s| s.problem.is_some()).await;
    f.failed(handle, task).await;
    let record = RunStore::inspect(f.state.path(), &f.h.run)
        .await
        .unwrap()
        .issues
        .results
        .values()
        .next()
        .unwrap()
        .clone();
    let artifact = IssueArtifact::from_record(&record).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let sentinel = outside.path().join("sentinel");
    std::fs::write(&sentinel, b"untouched").unwrap();
    symlink(outside.path(), f.files.path().join("out")).unwrap();
    assert!(f.directory.publish(artifact.clone()).await.is_err());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 1);
    std::fs::remove_file(f.files.path().join("out")).unwrap();
    let destination = f.files.path().join(artifact.path());
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    symlink(&sentinel, &destination).unwrap();
    assert!(f.directory.publish(artifact.clone()).await.is_err());
    std::fs::remove_file(&destination).unwrap();
    let reservation = destination
        .parent()
        .unwrap()
        .join(artifact.reservation_name());
    symlink(&sentinel, &reservation).unwrap();
    assert!(f.directory.publish(artifact).await.is_err());
    assert!(!destination.exists());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"untouched");
}
#[tokio::test]
async fn concurrent_publishers_accept_identical_receipts_but_only_one_foreign_owner_can_reserve_a_path()
 {
    let f = Fixture::new("concurrent");
    let (mut handle, task, _) = f.start(false, f.publisher(1, None), None).await;
    wait(&mut handle, |s| s.problem.is_some()).await;
    f.failed(handle, task).await;
    let mut record = RunStore::inspect(f.state.path(), &f.h.run)
        .await
        .unwrap()
        .issues
        .results
        .values()
        .next()
        .unwrap()
        .clone();
    record.artifact.as_mut().unwrap().path = "same/visit-2.json".into();
    let artifact = IssueArtifact::from_record(&record).unwrap();
    let (a, b) = tokio::join!(
        f.directory.publish(artifact.clone()),
        f.directory.publish(artifact.clone())
    );
    assert_eq!(a.unwrap(), b.unwrap());
    record.artifact.as_mut().unwrap().path = "different/visit-2.json".into();
    let original = IssueArtifact::from_record(&record).unwrap();
    record.receipt.run = RunId::new("other-run").unwrap();
    let other = IssueArtifact::from_record(&record).unwrap();
    let (a, b) = tokio::join!(
        f.directory.publish(original.clone()),
        f.directory.publish(other.clone())
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let expected = if a.is_ok() {
        original.bytes()
    } else {
        other.bytes()
    };
    assert_eq!(
        std::fs::read(f.files.path().join(original.path())).unwrap(),
        expected
    );
}
#[tokio::test]
async fn local_credential_rejections_also_publish_a_receipt_before_their_failed_route() {
    let f = Fixture::new("local-rejection");
    let store = RunStore::create(f.state.path(), f.h.clone()).await.unwrap();
    let mux = Arc::new(
        IssueExecutionMux::new(f.sdk.clone(), Some(f.agent.clone()))
            .with_workspace(f.directory.clone()),
    );
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    let done = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    let record = done.view.issues.results.values().next().unwrap();
    assert_eq!(record.receipt.origin, IssueResultOrigin::Local);
    assert!(record.receipt.request_fingerprint.is_none());
    assert_eq!(
        std::fs::read(f.files.path().join(&record.artifact.as_ref().unwrap().path)).unwrap(),
        record.bytes().unwrap()
    );
    assert_eq!(f.sdk.0.load(Ordering::SeqCst), 0);
    assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
}
#[tokio::test]
async fn pause_waits_for_local_publication_and_retains_completion_without_dispatching_the_successor()
 {
    let f = Fixture::new("pause-publication");
    let gate = Arc::new(Semaphore::new(0));
    let port = f.publisher(0, Some(gate.clone()));
    let (mut handle, task, _) = f.start(false, port.clone(), None).await;
    wait(&mut handle, |s| s.view.issues.results.len() == 1).await;
    let control = handle.clone();
    let pause = tokio::spawn(async move { control.control(Control::Pause).await });
    wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Stopping)
    })
    .await;
    assert!(!pause.is_finished());
    assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
    gate.add_permits(1);
    let paused = tokio::time::timeout(Duration::from_secs(5), pause)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(paused.state.phase, Phase::Paused));
    assert!(paused.state.counters.is_empty());
    assert!(
        paused
            .state
            .visits
            .values()
            .any(|v| matches!(v.completion, Some(Completion::Issue { .. })))
    );
    handle.control(Control::Resume).await.unwrap();
    f.finish(handle, task).await;
}
#[tokio::test]
async fn publication_deadline_is_a_local_barrier_failure_not_a_retryable_provider_failure() {
    let f = Fixture::new("deadline-publication");
    let port = f.publisher(0, Some(Arc::new(Semaphore::new(0))));
    let store = RunStore::create(f.state.path(), f.h.clone()).await.unwrap();
    let mux = Arc::new(
        IssueExecutionMux::new(f.sdk.clone(), Some(f.agent.clone()))
            .with_credentials(Arc::new(Credentials))
            .with_workspace(port)
            .with_publication_deadline(Duration::from_millis(10))
            .unwrap(),
    );
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    let stopped = wait(&mut handle, |s| s.problem.is_some()).await;
    assert!(stopped.problem.as_ref().unwrap().contains("deadline"));
    assert!(stopped.view.state.uncertain.is_empty());
    assert_eq!(
        stopped
            .view
            .issues
            .results
            .values()
            .next()
            .unwrap()
            .receipt
            .result
            .outcome,
        Outcome::Succeeded
    );
    f.failed(handle, task).await;
    let (handle, task, _) = f.start(true, f.directory.clone(), None).await;
    f.finish(handle, task).await;
}
#[tokio::test]
async fn uninterrupted_and_restarted_graph_traces_match_across_preparation_send_result_artifact_and_completion()
 {
    let baseline = Fixture::new("trace");
    let (handle, task, _) = baseline
        .start(false, baseline.directory.clone(), None)
        .await;
    let baseline_done = baseline.finish(handle, task).await;
    let baseline_history = RunStore::history(
        baseline.state.path(),
        &baseline.h.run,
        baseline_done.view.state.revision,
        0,
        100,
    )
    .await
    .unwrap();
    let expected: Vec<_> = baseline_history
        .visits
        .iter()
        .map(|v| {
            (
                v.node.clone(),
                v.context.clone(),
                v.started,
                v.completion.as_ref().map(|c| {
                    c.outcome(baseline.h.graph().node(&v.node).unwrap())
                        .unwrap()
                }),
            )
        })
        .collect();
    let baseline_prepared = &baseline_done
        .view
        .issues
        .operations
        .values()
        .next()
        .unwrap()
        .prepared;
    for (kind, fault) in [
        ("issue_prepared", CommitFault::Before),
        ("issue_prepared", CommitFault::During),
        ("issue_prepared", CommitFault::AfterCommit),
        ("issue_send_released", CommitFault::Before),
        ("issue_send_released", CommitFault::During),
        ("issue_result_recorded", CommitFault::AfterCommit),
        ("issue_artifact_published", CommitFault::Before),
        ("issue_artifact_published", CommitFault::During),
        ("issue_artifact_published", CommitFault::AfterCommit),
        ("completion", CommitFault::Before),
        ("completion", CommitFault::During),
        ("completion", CommitFault::AfterCommit),
    ] {
        let f = Fixture::new("trace");
        let (mut handle, task, _) = f
            .start(false, f.directory.clone(), Some((kind, fault)))
            .await;
        wait(&mut handle, |s| s.problem.is_some()).await;
        f.failed(handle, task).await;
        let interrupted = RunStore::inspect(f.state.path(), &f.h.run).await.unwrap();
        let captured = interrupted
            .issues
            .operations
            .values()
            .next()
            .map(|r| r.prepared.clone());
        let (mut handle, task, _) = f.start(true, f.directory.clone(), None).await;
        let completed = wait(&mut handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
        let record = completed.view.issues.results.values().next().unwrap();
        let revision = completed.view.state.revision;
        let duplicate = handle
            .observe(Observation {
                key: OperationKey {
                    run: f.h.run.clone(),
                    operation: record.receipt.operation.clone(),
                },
                visit: record.receipt.visit.clone(),
                epoch: 0,
                completion: record.completion().unwrap(),
            })
            .await
            .unwrap();
        assert!(duplicate.duplicate);
        assert_eq!(duplicate.revision, revision);
        let done = f.finish(handle, task).await;
        assert_eq!(
            done.view.header.fingerprint,
            baseline_done.view.header.fingerprint
        );
        assert_eq!(done.view.state.counters, baseline_done.view.state.counters);
        let recovered = &done
            .view
            .issues
            .operations
            .values()
            .next()
            .unwrap()
            .prepared;
        assert_eq!(recovered.request, baseline_prepared.request);
        assert_eq!(
            recovered.request_fingerprint,
            baseline_prepared.request_fingerprint
        );
        assert_eq!(
            recovered.connection_fingerprint,
            baseline_prepared.connection_fingerprint
        );
        if let Some(captured) = captured {
            assert_eq!(*recovered, captured);
            assert_eq!(*recovered, *baseline_prepared);
        } else {
            assert!(kind == "issue_prepared" && fault != CommitFault::AfterCommit);
            assert_ne!(recovered.visit, baseline_prepared.visit);
        }
        let history = RunStore::history(f.state.path(), &f.h.run, done.view.state.revision, 0, 100)
            .await
            .unwrap();
        let actual: Vec<_> = history
            .visits
            .iter()
            .map(|v| {
                (
                    v.node.clone(),
                    v.context.clone(),
                    v.started,
                    v.completion
                        .as_ref()
                        .map(|c| c.outcome(f.h.graph().node(&v.node).unwrap()).unwrap()),
                )
            })
            .collect();
        assert_eq!(actual, expected, "{kind} {fault:?}");
        assert_eq!(
            done.view
                .issues
                .results
                .values()
                .next()
                .unwrap()
                .receipt
                .result,
            baseline_done
                .view
                .issues
                .results
                .values()
                .next()
                .unwrap()
                .receipt
                .result
        );
        // Epoch/revision and unmeasured-tail evidence intentionally differ;
        // before a prepared intent commits, reserved unused IDs may leave gaps.
    }
}
#[tokio::test]
async fn lost_result_before_commit_requires_explicit_attributable_service_evidence_not_a_mutation_retry()
 {
    let f = Fixture::new("retained-service-proof");
    let (mut handle, task, _) = f
        .start(
            false,
            f.directory.clone(),
            Some(("issue_result_recorded", CommitFault::Before)),
        )
        .await;
    wait(&mut handle, |s| s.problem.is_some()).await;
    f.failed(handle, task).await;
    assert_eq!(f.sdk.0.load(Ordering::SeqCst), 1);
    let (mut handle, task, _) = f.start(true, f.directory.clone(), None).await;
    let uncertain = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert!(uncertain.view.issues.results.is_empty());
    assert_eq!(f.sdk.0.load(Ordering::SeqCst), 1);
    assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
    f.failed(handle, task).await;
    let mut store = RunStore::open(f.state.path(), &f.h.run, "project", "environment")
        .await
        .unwrap();
    let prepared = store
        .view()
        .issues
        .operations
        .values()
        .next()
        .unwrap()
        .prepared
        .clone();
    let key = OperationKey {
        run: prepared.run.clone(),
        operation: prepared.operation.clone(),
    };
    let (service_request, service_result) = f.sdk.1.lock().unwrap()[&key].clone();
    assert_eq!(service_request, prepared);
    let secret = Secret::new(TOKEN.into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    store.reconcile_issue_result(agentic_delivery_manager::runner::issue_reconciliation::IssueReconciliation {attribution:IssueAttribution::new(&prepared,store.view().state.epoch),expected_revision:store.view().state.revision,provenance:redactor.reason("Explicit fixture service receipt correlated to original request and stopped scope").unwrap(),quiescent:true,external_started:true,result:redactor.result(&service_result).unwrap()}).await.unwrap();
    store.close().await.unwrap();
    let (handle, task, _) = f.start(true, f.directory.clone(), None).await;
    // The earlier unclean shutdown established an administrative hold. Recovery
    // first records completion under that hold; explicit Resume releases routes.
    let mut handle = handle;
    let status = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Paused | Phase::Completed { .. })
    })
    .await;
    if matches!(status.view.state.phase, Phase::Paused) {
        handle.control(Control::Resume).await.unwrap();
    }
    let done = f.finish(handle, task).await;
    assert_eq!(done.view.issues.reconciliation.len(), 1);
    assert_eq!(
        done.view
            .issues
            .operations
            .values()
            .next()
            .unwrap()
            .prepared,
        prepared
    );
}
#[tokio::test]
async fn a_valid_looking_artifact_alone_never_proves_a_released_create_executed() {
    let f = Fixture::new("artifact-not-proof");
    let (mut handle, task, _) = f
        .start(
            false,
            f.directory.clone(),
            Some(("issue_send_released", CommitFault::AfterCommit)),
        )
        .await;
    wait(&mut handle, |s| s.problem.is_some()).await;
    f.failed(handle, task).await;
    assert_eq!(f.sdk.0.load(Ordering::SeqCst), 0);
    let view = RunStore::inspect(f.state.path(), &f.h.run).await.unwrap();
    assert!(view.issues.results.is_empty());
    let prepared = &view.issues.operations.values().next().unwrap().prepared;
    let visit = &view.state.visits[&prepared.visit];
    let secret = Secret::new(TOKEN.into()).unwrap();
    let fake = IssueResultRecord::new(
        &f.h,
        visit,
        Some(prepared),
        CredentialRedactor::new([&secret])
            .result(&response())
            .unwrap(),
        IssueResultOrigin::Provider {
            external_started: true,
        },
    )
    .unwrap();
    f.directory
        .publish(IssueArtifact::from_record(&fake).unwrap())
        .await
        .unwrap();
    let (mut handle, task, _) = f.start(true, f.directory.clone(), None).await;
    let uncertain = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert!(uncertain.view.issues.results.is_empty());
    assert_eq!(f.sdk.0.load(Ordering::SeqCst), 0);
    assert_eq!(f.agent.calls.load(Ordering::SeqCst), 0);
    assert!(handle.shutdown().await.is_err());
    assert!(task.await.unwrap().is_err());
}
