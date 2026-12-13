use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::{CommitFault, RunStore},
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, ManualClock},
        issue_execution::*,
        issue_files::*,
        issue_records::*,
        ports::*,
        records::*,
    },
    validation::validate_workflow_in_factory,
};
use cap_std::{ambient_authority, fs::Dir};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
const TOKEN: &str = "request-file-credential-0123456789";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new(TOKEN.into())
    }
}
#[derive(Default)]
struct Sdk(Mutex<Vec<PreparedIssueRequest>>);
impl IssueExecutor for Sdk {
    fn execute<'a>(
        &'a self,
        p: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.0.lock().unwrap().push(p.clone());
            let IssueAction::CommentAdd { issue, body } = &p.request.action else {
                panic!("wrong operation")
            };
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(IssueResult {
                    schema_version: 1,
                    operation: Operation::CommentAdd,
                    outcome: Outcome::Succeeded,
                    error: None,
                    data: ResultData::Comment(Comment {
                        issue: issue.clone(),
                        id: Some("comment-1".into()),
                        body: body.clone(),
                        author: None,
                        created_at: None,
                        system: false,
                    }),
                }),
                external_started: true,
            })
        })
    }
}
fn reference() -> serde_json::Value {
    serde_json::json!({"connection":"primary","provider":"github","scope":{"kind":"repository","owner":"example","repository":"project"},"native":{"kind":"number","number":12}})
}
fn envelope(body: &str) -> Vec<u8> {
    serde_json::to_vec(
        &serde_json::json!({"schema_version":1,"arguments":{"body":body},"target":reference()}),
    )
    .unwrap()
}
fn header(literal: bool) -> FrozenRun {
    let mut f = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let target = if literal {
        ",target={'connection':'primary','provider':'github','scope':{'kind':'repository','owner':'example','repository':'project'},'native':{'kind':'number','number':12}}"
    } else {
        ""
    };
    let source = format!(
        "from adm import workflow,issue,terminal,route\nworkflow('files','post',[issue('post','primary','comment_add',request_file='input.json'{target}),terminal('ok','Posted','succeeded'),terminal('error','Rejected','failed')],[route('post','succeeded','ok'),route('post','not_found','error'),route('post','unsupported','error'),route('post','conflict','error'),route('post','failed','error')])"
    );
    let graph = evaluate("files.py", &source, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow_in_factory(
        graph,
        "files.py",
        &f.agents,
        2,
        &f.issue_trackers,
        &Limits::default(),
    )
    .unwrap();
    f.workflows.clear();
    f.workflows.insert(
        "files".into(),
        SourcedWorkflow {
            source: "files.py".into(),
            graph,
        },
    );
    f.sources.insert("files.py".into(), source);
    FrozenRun::new(
        f,
        "files",
        RunId::new("file-run").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn workspace(root: &Path) -> Arc<DirectoryWorkspace> {
    Arc::new(
        DirectoryWorkspace::new(Dir::open_ambient_dir(root, ambient_authority()).unwrap(), 2)
            .unwrap(),
    )
}
async fn wait(handle: &mut Handle, predicate: impl Fn(&Status) -> bool) -> Status {
    tokio::time::timeout(Duration::from_secs(5), async {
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
fn spawn(
    store: RunStore,
    sdk: Arc<Sdk>,
    port: Arc<dyn IssueWorkspacePort>,
    limits: IssuePreparationLimits,
) -> (Handle, tokio::task::JoinHandle<Result<()>>) {
    let mux = Arc::new(
        IssueExecutionMux::new(sdk, None)
            .with_credentials(Arc::new(Credentials))
            .with_workspace(port)
            .with_preparation_limits(limits)
            .unwrap(),
    );
    Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap()
}
async fn run(bytes: Option<&[u8]>, literal: bool) -> (Status, Vec<PreparedIssueRequest>) {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    if let Some(bytes) = bytes {
        std::fs::write(root.path().join("input.json"), bytes).unwrap();
    }
    let sdk = Arc::new(Sdk::default());
    let store = RunStore::create(state.path(), header(literal))
        .await
        .unwrap();
    let db = store.directory().join("run.sqlite3");
    let (mut handle, task) = spawn(
        store,
        sdk.clone(),
        workspace(root.path()),
        IssuePreparationLimits::default(),
    );
    let done = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    assert!(done.problem.is_none());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    assert!(
        !std::fs::read(db)
            .unwrap()
            .windows(TOKEN.len())
            .any(|w| w == TOKEN.as_bytes())
    );
    let requests = sdk.0.lock().unwrap().clone();
    (done, requests)
}
#[tokio::test]
async fn runtime_file_captures_exact_arguments_and_qualified_file_or_declared_target() {
    let body = "# Review\nKeep `$(not a shell)` and --literal; unicode ✓ unchanged.";
    for literal in [false, true] {
        let bytes = if literal {
            serde_json::to_vec(&serde_json::json!({"schema_version":1,"arguments":{"body":body}}))
                .unwrap()
        } else {
            envelope(body)
        };
        let (done, requests) = run(Some(&bytes), literal).await;
        assert_eq!(requests.len(), 1);
        let IssueAction::CommentAdd { body: captured, .. } = &requests[0].request.action else {
            panic!()
        };
        assert_eq!(captured, body);
        assert_eq!(done.view.issues.operations.len(), 1);
    }
}
#[tokio::test]
async fn missing_malformed_duplicate_key_oversized_and_conflicting_files_are_definitive_local_failures()
 {
    let duplicate = format!(
        "{{\"schema_version\":1,\"arguments\":{{\"body\":\"first\",\"body\":\"second\"}},\"target\":{}}}",
        reference()
    );
    let mut foreign = reference();
    foreign["scope"]["repository"] = "foreign".into();
    let cases:Vec<(Option<Vec<u8>>,bool,ErrorKind)>=vec![
  (None,false,ErrorKind::InvalidInput),(Some(b"{".to_vec()),false,ErrorKind::InvalidInput),(Some(vec![255]),false,ErrorKind::InvalidInput),
  (Some(b"{\"schema_version\":1,\"schema_version\":2,\"arguments\":{}}".to_vec()),false,ErrorKind::InvalidInput),
  (Some(duplicate.into_bytes()),false,ErrorKind::InvalidInput),
  (Some(serde_json::to_vec(&serde_json::json!({"schema_version":2,"arguments":{"body":"body"},"target":reference()})).unwrap()),false,ErrorKind::UnsupportedVersion),
  (Some(serde_json::to_vec(&serde_json::json!({"schema_version":1,"arguments":{"body":"body"},"target":reference(),"operation":"create"})).unwrap()),false,ErrorKind::InvalidInput),
  (Some(b"{\"schema_version\":1,\"arguments\":{\"body\":{\"from_node\":\"agent\"}}}".to_vec()),false,ErrorKind::InvalidInput),
  (Some(b"{\"schema_version\":1,\"arguments\":{\"body\":\"body\"},\"target\":null}".to_vec()),false,ErrorKind::InvalidInput),
  (Some(b"{\"schema_version\":1,\"target\":{}}".to_vec()),false,ErrorKind::InvalidInput),
  (Some(serde_json::to_vec(&serde_json::json!({"schema_version":1,"arguments":{"body":"body"},"target":foreign})).unwrap()),false,ErrorKind::InvalidInput),
  (Some(envelope("duplicate declared target")),true,ErrorKind::InvalidInput),
  (Some(envelope(TOKEN)),false,ErrorKind::InvalidInput),(Some(vec![b'x';MAX_ISSUE_REQUEST_BYTES+1]),false,ErrorKind::Limit),
 ];
    for (bytes, literal, kind) in cases {
        let (done, requests) = run(bytes.as_deref(), literal).await;
        assert!(requests.is_empty());
        assert!(done.view.issues.operations.is_empty());
        let r = &done.view.issues.results.values().next().unwrap().receipt;
        assert_eq!(r.result.error.as_ref().unwrap().kind, kind);
        assert!(r.request_fingerprint.is_none());
        assert!(!r.origin.external_started());
    }
}
struct BrokenPort {
    calls: AtomicUsize,
    oversize: bool,
}
impl IssueWorkspacePort for BrokenPort {
    fn read(&self, _: String, limit: usize) -> FileFuture<'_, Vec<u8>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if self.oversize {
                Ok(vec![b'x'; limit + 1])
            } else {
                std::future::pending().await
            }
        })
    }
}
#[tokio::test]
async fn custom_port_deadlines_and_byte_limits_are_enforced_without_blocking_the_coordinator() {
    for oversize in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let sdk = Arc::new(Sdk::default());
        let port = Arc::new(BrokenPort {
            calls: AtomicUsize::new(0),
            oversize,
        });
        let store = RunStore::create(root.path(), header(false)).await.unwrap();
        let (mut handle, task) = spawn(
            store,
            sdk.clone(),
            port.clone(),
            IssuePreparationLimits {
                request_bytes: 1000,
                deadline: Duration::from_millis(10),
            },
        );
        let done = wait(&mut handle, |s| {
            matches!(s.view.state.phase, Phase::Completed { .. })
        })
        .await;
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
            ErrorKind::Limit
        );
        assert_eq!(port.calls.load(Ordering::SeqCst), 1);
        assert!(sdk.0.lock().unwrap().is_empty());
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
    }
}
#[tokio::test]
async fn pause_preempts_an_unfinished_read_without_waiting_for_its_deadline_or_fabricating_intent()
{
    let root = tempfile::tempdir().unwrap();
    let h = header(false);
    let sdk = Arc::new(Sdk::default());
    let port = Arc::new(BrokenPort {
        calls: AtomicUsize::new(0),
        oversize: false,
    });
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let (handle, task) = spawn(
        store,
        sdk.clone(),
        port.clone(),
        IssuePreparationLimits::default(),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while port.calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let paused = tokio::time::timeout(Duration::from_secs(1), handle.control(Control::Pause))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(paused.state.phase, Phase::Paused));
    assert!(paused.issues.operations.is_empty());
    assert!(paused.issues.results.is_empty());
    assert!(sdk.0.lock().unwrap().is_empty());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert!(store.view().state.visits.is_empty());
    store.close().await.unwrap();
}
#[tokio::test]
async fn file_edit_or_disappearance_after_preparation_cannot_change_recovered_request_or_trigger_a_reread()
 {
    let files = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(files.path().join("input.json"), envelope("original body")).unwrap();
    let h = header(false);
    let sdk = Arc::new(Sdk::default());
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    store
        .failure_injector()
        .next_transition("issue_send_released", CommitFault::Before);
    let (mut handle, task) = spawn(
        store,
        sdk.clone(),
        workspace(files.path()),
        IssuePreparationLimits::default(),
    );
    let stopped = wait(&mut handle, |s| s.problem.is_some()).await;
    assert!(sdk.0.lock().unwrap().is_empty());
    let before = stopped
        .view
        .issues
        .operations
        .values()
        .next()
        .unwrap()
        .prepared
        .clone();
    assert_eq!(
        stopped
            .view
            .issues
            .operations
            .values()
            .next()
            .unwrap()
            .stage,
        IssueSendStage::Prepared
    );
    assert!(handle.shutdown().await.is_err());
    assert!(task.await.unwrap().is_err());
    std::fs::write(files.path().join("input.json"), envelope("different body")).unwrap();
    std::fs::remove_file(files.path().join("input.json")).unwrap();
    let port = Arc::new(BrokenPort {
        calls: AtomicUsize::new(0),
        oversize: false,
    });
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    let (mut handle, task) = spawn(
        store,
        sdk.clone(),
        port.clone(),
        IssuePreparationLimits::default(),
    );
    let done = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    assert_eq!(port.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        sdk.0.lock().unwrap().as_slice(),
        std::slice::from_ref(&before)
    );
    assert_eq!(
        done.view
            .issues
            .operations
            .values()
            .next()
            .unwrap()
            .prepared,
        before
    );
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
}
#[tokio::test]
async fn request_path_substitutions_encode_identities_as_single_literal_components() {
    let root = tempfile::tempdir().unwrap();
    let mut h = header(false);
    h.run = RunId::new("run/../{visit}/unicode-✓").unwrap();
    let visit = Visit {
        id: VisitId::new("visit-3").unwrap(),
        ordinal: 3,
        token: TokenId::new("token-2").unwrap(),
        node: "post".into(),
        context: VisitContext {
            proposal: h.proposal.clone(),
            task: None,
        },
        ancestry: vec![],
        lineage: vec![],
        operation: Some(OperationId::new("operation-4").unwrap()),
        question: None,
        session: None,
        status: VisitStatus::Intent,
        started: false,
        completion: None,
    };
    let path = agentic_delivery_manager::runner::issue_results::issue_workspace_path(
        "input/{run}/{token}/{visit}.json",
        &h,
        &visit,
        false,
    )
    .unwrap();
    assert_eq!(path.split('/').count(), 4);
    assert!(path.contains("%2F"));
    assert!(path.contains("%7Bvisit%7D"));
    std::fs::create_dir_all(root.path().join(&path).parent().unwrap()).unwrap();
    std::fs::write(root.path().join(&path), envelope("literal identity")).unwrap();
    assert_eq!(
        workspace(root.path()).read(path, 1024).await.unwrap(),
        envelope("literal identity")
    );
}
#[tokio::test]
async fn directory_workspace_rejects_traversal_absolute_paths_and_nonregular_inputs() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("directory")).unwrap();
    let port = workspace(root.path());
    for path in [
        "../escape",
        "/absolute",
        "x/../../escape",
        "x\\escape",
        "{run}/input.json",
        "directory",
    ] {
        assert!(port.read(path.into(), 1024).await.is_err(), "{path}");
    }
    assert!(port.read("directory".into(), 0).await.is_err());
    assert!(
        IssuePreparationLimits {
            request_bytes: 0,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}
#[cfg(unix)]
#[tokio::test]
async fn symlinks_even_contained_ones_and_fifos_never_become_request_files() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("real"), b"inside").unwrap();
    std::fs::write(outside.path().join("input.json"), envelope("outside")).unwrap();
    symlink("real", root.path().join("contained")).unwrap();
    symlink(outside.path(), root.path().join("escape")).unwrap();
    symlink(
        outside.path().join("input.json"),
        root.path().join("input.json"),
    )
    .unwrap();
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        root.path().join("fifo"),
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .unwrap();
    let port = workspace(root.path());
    for path in ["contained", "escape/input.json", "input.json", "fifo"] {
        assert!(
            tokio::time::timeout(Duration::from_secs(1), port.read(path.into(), 1024))
                .await
                .unwrap()
                .is_err()
        );
    }
    let state = tempfile::tempdir().unwrap();
    let sdk = Arc::new(Sdk::default());
    let store = RunStore::create(state.path(), header(false)).await.unwrap();
    let (mut handle, task) = spawn(store, sdk.clone(), port, IssuePreparationLimits::default());
    let done = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    assert!(done.view.issues.operations.is_empty());
    assert!(sdk.0.lock().unwrap().is_empty());
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
}
#[cfg(unix)]
#[tokio::test]
async fn replacing_an_ancestor_with_a_symlink_cannot_race_a_read_outside_the_capability() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("current")).unwrap();
    std::fs::write(root.path().join("current/input"), b"inside").unwrap();
    std::fs::write(outside.path().join("input"), b"outside").unwrap();
    let port = workspace(root.path());
    let base = root.path().to_path_buf();
    let foreign = outside.path().to_path_buf();
    let thread = std::thread::spawn(move || {
        for _ in 0..200 {
            std::fs::rename(base.join("current"), base.join("saved")).unwrap();
            symlink(&foreign, base.join("current")).unwrap();
            std::fs::remove_file(base.join("current")).unwrap();
            std::fs::rename(base.join("saved"), base.join("current")).unwrap();
        }
    });
    for _ in 0..100 {
        if let Ok(bytes) = port.read("current/input".into(), 1024).await {
            assert_eq!(bytes, b"inside");
        }
    }
    thread.join().unwrap();
}
