use agentic_delivery_manager::{
    issues::{
        backlog::BacklogMdAdapter,
        integrations::*,
        process::{fake::*, *},
        *,
    },
    runner::{
        issue_execution::{IssueCallOutcome, IssueExecutor},
        issue_records::*,
        records::*,
    },
};
use std::{
    collections::BTreeMap,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
};
pub const SAFE_CONFIG: &str = "project_name: Example\nstatuses: [To Do, Review Needed, Done]\nlabels: [bug, docs]\nauto_commit: false\nremote_operations: false\nauto_open_browser: false\ndefault_port: 6420\ntask_prefix: task\ncheck_active_branches: false\nfilesystem_only: true\n";
pub struct Fixture {
    pub root: tempfile::TempDir,
    pub scope: Arc<FakeProcessScope>,
    pub connection: TrackerConnection,
    pub executor: TrackerIntegrations,
    next: AtomicU64,
}
impl Fixture {
    pub fn new(config: &str) -> Self {
        Self::with_stop_on_cancel(config, true)
    }
    pub fn with_stop_on_cancel(config: &str, stop_on_cancel: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("tracker/backlog/tasks")).unwrap();
        std::fs::write(root.path().join("tracker/backlog/config.yml"), config).unwrap();
        let connection = TrackerConnection::BacklogMd {
            root: "tracker".into(),
            executable: Some("explicit-backlog".into()),
        };
        let scope = Arc::new(FakeProcessScope::new(
            Containment::TrackedDescendants,
            stop_on_cancel,
        ));
        let port = Arc::new(
            NativeProcessPort::new(
                &connection,
                cap_std::fs::Dir::open_ambient_dir(root.path(), cap_std::ambient_authority())
                    .unwrap(),
                NativeEnvironment::new(BTreeMap::new()).unwrap(),
                Some(scope.clone()),
                ProcessLimits::default(),
            )
            .unwrap(),
        );
        let adapter = Arc::new(BacklogMdAdapter::new(port).unwrap());
        let executor = TrackerIntegrations::new(
            BTreeMap::from([(
                "primary".into(),
                (connection.clone(), adapter as Arc<dyn TrackerAdapter>),
            )]),
            IntegrationLimits::default(),
        )
        .unwrap();
        Self {
            root,
            scope,
            connection,
            executor,
            next: AtomicU64::new(0),
        }
    }
    pub fn script(&self, body: &str) {
        self.scope.push(Script::output("1.57.4\n"));
        self.scope.push(Script::output(body));
    }
    pub async fn call(&self, action: IssueAction) -> IssueCallOutcome {
        let request = IssueRequest {
            schema_version: 1,
            connection: "primary".into(),
            action,
        };
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let prepared = PreparedIssueRequest {
            schema_version: 1,
            run: RunId::new("native-run").unwrap(),
            visit: VisitId::new(format!("visit-{n}")).unwrap(),
            operation: OperationId::new(format!("operation-{n}")).unwrap(),
            request_fingerprint: issue_digest(&request).unwrap(),
            connection_fingerprint: issue_digest(&self.connection).unwrap(),
            request,
            binding_snapshot: None,
        };
        self.executor
            .execute(&prepared, &self.connection, None)
            .await
            .unwrap()
    }
    pub fn reference(&self, id: &str) -> IssueRef {
        IssueRef {
            connection: "primary".into(),
            provider: Provider::BacklogMd,
            scope: self.connection.scope().unwrap(),
            native: NativeIssueId::Local { id: id.into() },
        }
    }
}
pub fn result(outcome: IssueCallOutcome) -> IssueResult {
    match outcome {
        IssueCallOutcome::Confirmed { result, .. } => *result,
        IssueCallOutcome::Sanitized { result, .. } => result.into_result(),
        _ => panic!("expected an attributable native result"),
    }
}
pub fn task(id: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"title":"A native task","status":"Review Needed","archived":false,"assignees":["@reader"],"labels":["bug"],"dependencies":["task-2"],"parentTaskId":null,"isReady":true,"description":"Exact **Markdown**\n\nKeep it.","path":format!("backlog/tasks/{id} - title.md"),"dependencyGraph":{"root":id,"nodes":[{"id":"task-99"}],"edges":[{"from":id,"to":"task-99"}]},"comments":[]})
}
pub fn list(items: Vec<serde_json::Value>) -> String {
    serde_json::json!({"schemaVersion":1,"kind":"task-list","tasks":items}).to_string()
}
pub fn view(task: serde_json::Value) -> String {
    serde_json::json!({"schemaVersion":1,"kind":"task-view","task":task}).to_string()
}
