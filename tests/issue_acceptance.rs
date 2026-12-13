use agentic_delivery_manager::{
    issues::{
        github::GithubAdapter,
        http::{fake::*, *},
        integrations::*,
        *,
    },
    load_factory,
    model::TerminalResult,
    run_store::RunStore,
    runner::{
        fakes::{FakeContexts, FakeExecutor, ManualClock},
        issue_execution::IssueExecutionMux,
        ports::*,
        records::*,
        *,
    },
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
const API: &str = "https://acceptance.invalid/api/v3";
const A1: &str = "fake-alpha-first-credential-0123456789";
const A2: &str = "fake-alpha-rotated-credential-0123456789";
const B1: &str = "fake-bravo-only-credential-0123456789";
struct Credentials {
    alpha: Mutex<VecDeque<&'static str>>,
    resolutions: Mutex<Vec<String>>,
}
impl Credentials {
    fn new() -> Self {
        Self {
            alpha: Mutex::new(VecDeque::from([A1, A2])),
            resolutions: Mutex::new(Vec::new()),
        }
    }
}
impl CredentialPort for Credentials {
    fn resolve(
        &self,
        reference: &CredentialReference,
    ) -> std::result::Result<Secret, CredentialError> {
        self.resolutions
            .lock()
            .unwrap()
            .push(reference.name().into());
        let value = match reference.name() {
            "ALPHA_TOKEN" => self.alpha.lock().unwrap().pop_front().unwrap_or(A2),
            "BRAVO_TOKEN" => B1,
            _ => panic!("an unused connection must not resolve credentials"),
        };
        Secret::new(value.into())
    }
}
struct Audit {
    fake: Arc<FakeHttpBackend>,
    expected: Mutex<VecDeque<&'static str>>,
    seen: AtomicUsize,
}
impl HttpBackend for Audit {
    fn exchange<'a>(&'a self, attempt: HttpAttempt<'a>) -> HttpFuture<'a, HttpIncoming> {
        Box::pin(async move {
            let (name, header) = attempt.authorization_header()?;
            assert_eq!(name, "authorization");
            let expected = self
                .expected
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected authenticated exchange");
            assert!(
                header.to_str().unwrap() == format!("Bearer {expected}"),
                "credential scope/rotation mismatch"
            );
            self.seen.fetch_add(1, Ordering::SeqCst);
            self.fake.exchange(attempt).await
        })
    }
}
fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
fn manifest() -> String {
    format!(
        "schema_version=2\nname='native-acceptance'\n[issue_trackers.alpha]\nprovider='github'\napi_base='{API}'\nrepository='acme/one'\ncredential_env='ALPHA_TOKEN'\n[issue_trackers.bravo]\nprovider='github'\napi_base='{API}'\nrepository='acme/two'\ncredential_env='BRAVO_TOKEN'\n[issue_trackers.linear_unused]\nprovider='linear'\napi_base='https://linear.invalid/graphql'\nteam='11111111-1111-4111-8111-111111111111'\nauthentication='api_key'\ncredential_env='UNUSED_LINEAR_TOKEN'\n"
    )
}
fn target(name: &str, repo: &str) -> String {
    format!(
        "{{'connection':'{name}','provider':'github','scope':{{'kind':'repository','owner':'acme','repository':'{repo}'}},'native':{{'kind':'number','number':12,'api_id':None}}}}"
    )
}
fn header(root: &Path, code: &str) -> FrozenRun {
    put(root, ".adm/project.toml", &manifest());
    put(
        root,
        ".adm/agents/worker.yaml",
        "id: worker\nharness: pi\ninstructions: Fake only. Tracker tools and MCP are not installed by ADM.\nskills: []\n",
    );
    put(root, ".adm/workflows/acceptance.py", code);
    let factory = load_factory(root).unwrap();
    FrozenRun::new(
        factory,
        "acceptance",
        RunId::new("native-acceptance").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn issue(repo: &str, id: u64, echo: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"number":12,"repository_url":format!("{API}/repos/acme/{repo}"),"url":format!("{API}/repos/acme/{repo}/issues/12"),"title":"Native captured issue","body":format!("provider echo {echo}"),"state":"open","labels":[],"assignees":[]})
}
fn registry(
    h: &FrozenRun,
    alpha: Arc<FakeHttpBackend>,
    bravo: Arc<FakeHttpBackend>,
    alpha_tokens: Vec<&'static str>,
    bravo_tokens: Vec<&'static str>,
    limits: IntegrationLimits,
) -> (Arc<TrackerIntegrations>, Vec<Arc<Audit>>) {
    let mut bindings = ConfiguredAdapters::new();
    let mut audits = Vec::new();
    for (name, fake, tokens) in [
        ("alpha", alpha, alpha_tokens),
        ("bravo", bravo, bravo_tokens),
    ] {
        let cfg = h.factory.issue_trackers[name].clone();
        let audit = Arc::new(Audit {
            fake,
            expected: Mutex::new(tokens.into()),
            seen: AtomicUsize::new(0),
        });
        let client = Arc::new(
            HttpClient::with_backend(
                HttpScope::from_connection(name, &cfg).unwrap(),
                HttpLimits::default(),
                audit.clone(),
            )
            .unwrap(),
        );
        bindings.insert(
            name.into(),
            (
                cfg,
                Arc::new(GithubAdapter::new(client)) as Arc<dyn TrackerAdapter>,
            ),
        );
        audits.push(audit);
    }
    (
        Arc::new(TrackerIntegrations::new(bindings, limits).unwrap()),
        audits,
    )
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
fn routes(node: &str, success: &str) -> String {
    Operation::Get
        .outcomes()
        .into_iter()
        .map(|o| format!("route('{node}','{}','{success}')", o.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}
#[tokio::test]
async fn native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes()
 {
    let root = tempfile::tempdir().unwrap();
    let a = target("alpha", "one");
    let b = target("bravo", "two");
    let code = format!(
        "from adm import workflow,issue,agent,terminal,route,fork,join\nworkflow('acceptance','split',[fork('split',['get-a','get-b','review'],'joined'),issue('get-a','alpha','get',target={a},result_file='results/a-{{visit}}.json'),issue('get-b','bravo','get',target={b},result_file='results/b-{{visit}}.json'),agent('review','worker',['ok']),join('joined','split','empty'),issue('empty','alpha','list',result_file='results/query-{{visit}}.json'),agent('after-empty','worker',['ok']),terminal('own-end','Factory delivery endpoint','succeeded'),terminal('bad','Unexpected query','failed')],[{},{},route('review','ok','joined'),route('empty','empty','after-empty'),route('empty','succeeded','bad'),route('empty','not_found','bad'),route('empty','unsupported','bad'),route('empty','conflict','bad'),route('empty','failed','bad'),route('after-empty','ok','own-end')])",
        routes("get-a", "joined"),
        routes("get-b", "joined")
    );
    let h = header(root.path(), &code);
    let fingerprint = h.fingerprint.clone();
    let alpha = Arc::new(FakeHttpBackend::default());
    alpha.push(Script::json(200, &issue("one", 101, A1).to_string()));
    alpha.push(Script::json(200, "[]"));
    let bravo = Arc::new(FakeHttpBackend::default());
    bravo.push(Script::json(200, &issue("two", 202, B1).to_string()));
    let (integrations, audits) = registry(
        &h,
        alpha.clone(),
        bravo.clone(),
        vec![A1, A2],
        vec![B1],
        IntegrationLimits::default(),
    );
    let credentials = Arc::new(Credentials::new());
    let agent = Arc::new(FakeExecutor::default());
    for node in ["review", "after-empty"] {
        agent.script(
            node,
            [Evidence::Completed(Completion::Agent {
                outcome: "ok".into(),
            })],
        );
    }
    let mux = Arc::new(
        IssueExecutionMux::new(integrations, Some(agent.clone()))
            .with_credentials(credentials.clone())
            .with_workspace(Arc::new(
                agentic_delivery_manager::runner::issue_files::DirectoryWorkspace::new(
                    cap_std::fs::Dir::open_ambient_dir(root.path(), cap_std::ambient_authority())
                        .unwrap(),
                    2,
                )
                .unwrap(),
            )),
    );
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    put(
        root.path(),
        ".adm/project.toml",
        &manifest()
            .replace(API, "https://changed.invalid")
            .replace("acme/one", "other/repo"),
    );
    put(
        root.path(),
        ".adm/workflows/acceptance.py",
        "raise Exception('LIVE_MANIFEST_MUST_NOT_BE_EVALUATED')",
    );
    let (mut handle, task) = Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options {
            max_in_flight: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let status = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    assert_eq!(
        status.view.state.phase,
        Phase::Completed {
            result: TerminalResult::Succeeded
        }
    );
    assert_eq!(status.view.issues.results.len(), 3);
    assert_eq!(agent.starts().len(), 2);
    assert!(agent.starts().iter().all(|r|matches!(&r.kind,RequestKind::Agent {harness,skills,..} if harness=="pi"&&skills.is_empty())));
    let records: Vec<_> = status
        .view
        .issues
        .results
        .values()
        .filter_map(|r| match &r.receipt.result.data {
            ResultData::Issue(record) => Some(record),
            _ => None,
        })
        .collect();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0].reference.scope, records[1].reference.scope);
    assert!(
        records
            .iter()
            .all(|r| matches!(r.reference.native, NativeIssueId::Number { number: 12, .. }))
    );
    assert!(
        status
            .view
            .issues
            .results
            .values()
            .any(|r| r.receipt.result.outcome == Outcome::Empty)
    );
    for result in status.view.issues.results.values() {
        let bytes = String::from_utf8(result.bytes().unwrap()).unwrap();
        for secret in [A1, A2, B1] {
            assert!(!bytes.contains(secret));
        }
    }
    assert_eq!(alpha.calls().len(), 2);
    assert_eq!(bravo.calls().len(), 1);
    for call in alpha.calls().into_iter().chain(bravo.calls()) {
        assert_eq!(call.method, HttpMethod::Get);
        assert!(call.target.as_str().starts_with(API));
        assert!(!call.target.as_str().contains("changed.invalid"));
    }
    assert_eq!(audits[0].seen.load(Ordering::SeqCst), 2);
    assert_eq!(audits[1].seen.load(Ordering::SeqCst), 1);
    assert!(
        !credentials
            .resolutions
            .lock()
            .unwrap()
            .iter()
            .any(|n| n == "UNUSED_LINEAR_TOKEN")
    );
    assert_eq!(
        credentials
            .resolutions
            .lock()
            .unwrap()
            .iter()
            .filter(|n| n.as_str() == "ALPHA_TOKEN")
            .count(),
        2
    );
    let files: Vec<_> = std::fs::read_dir(root.path().join("results"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(
        files
            .iter()
            .filter(|p| p.extension().is_some_and(|s| s == "json"))
            .count(),
        3
    );
    for path in files {
        let bytes = std::fs::read(path).unwrap();
        for secret in [A1, A2, B1] {
            assert!(!String::from_utf8_lossy(&bytes).contains(secret));
        }
    }
    for absent in [".pi", ".mcp.json", ".claude", ".codex"] {
        assert!(!root.path().join(absent).exists());
    }
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    let inspected = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(inspected.header.fingerprint, fingerprint);
    assert!(
        matches!(&inspected.header.factory.issue_trackers["alpha"],TrackerConnection::Github {repository,api_base,..} if repository=="acme/one"&&api_base==API)
    );
}
#[tokio::test]
async fn timed_out_native_comment_stays_reconciliation_required_and_never_routes_failed_or_reposts_on_restart()
 {
    let root = tempfile::tempdir().unwrap();
    let code = format!(
        "from adm import workflow,issue,terminal,route\nworkflow('acceptance','append',[issue('append','alpha','comment_add',target={},arguments={{'body':'Review finding'}}),terminal('own-end','Acknowledged','succeeded'),terminal('bad','Do not infer failure','failed')],[route('append','succeeded','own-end'),route('append','not_found','bad'),route('append','unsupported','bad'),route('append','conflict','bad'),route('append','failed','bad')])",
        target("alpha", "one")
    );
    let h = header(root.path(), &code);
    let alpha = Arc::new(FakeHttpBackend::default());
    alpha.push(Script::json(200, &issue("one", 101, "").to_string()));
    alpha.push(Script::Pending);
    let bravo = Arc::new(FakeHttpBackend::default());
    let (integrations, _) = registry(
        &h,
        alpha.clone(),
        bravo,
        vec![A1, A1],
        vec![],
        IntegrationLimits {
            operation_deadline: Duration::from_millis(50),
            cancellation_grace: Duration::from_millis(5),
            ..Default::default()
        },
    );
    let mux = Arc::new(
        IssueExecutionMux::new(integrations, None).with_credentials(Arc::new(Credentials::new())),
    );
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
    assert!(status.view.issues.results.is_empty());
    assert_eq!(alpha.calls().len(), 2);
    assert_eq!(alpha.calls()[1].method, HttpMethod::Post);
    assert!(status.view.state.counters.is_empty());
    assert!(
        status
            .view
            .state
            .visits
            .values()
            .all(|v| v.completion.is_none())
    );
    handle.control(Control::Reconcile).await.unwrap();
    wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await;
    assert_eq!(alpha.calls().len(), 2);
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
    assert_eq!(alpha.calls().len(), 2);
    assert!(handle.shutdown().await.is_err());
    assert!(task.await.unwrap().is_err());
}
