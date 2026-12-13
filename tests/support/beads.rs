use agentic_delivery_manager::{
    issues::{
        beads::BeadsAdapter,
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
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
pub const SAFE_CONFIG: &str = "dolt.mode: embedded\nrouting.mode: explicit\nrouting.default: .\ndolt.auto-start: false\ndolt.auto-push: false\nbackup.enabled: false\nimport.auto: false\nexport.auto: false\nexport.git-add: false\nno-hooks: true\n";
pub struct Fixture {
    pub root: tempfile::TempDir,
    pub scope: Arc<FakeProcessScope>,
    pub connection: TrackerConnection,
    pub executor: TrackerIntegrations,
    next: AtomicU64,
}
impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("tracker/.beads")).unwrap();
        std::fs::write(root.path().join("tracker/.beads/config.yaml"), SAFE_CONFIG).unwrap();
        std::fs::write(root.path().join("tracker/.beads/.local_version"), "1.4.0").unwrap();
        std::fs::write(root.path().join("tracker/.beads/metadata.json"),r#"{"backend":"dolt","dolt_mode":"embedded","dolt_database":"project","project_id":"project-uuid"}"#).unwrap();
        let connection = TrackerConnection::Beads {
            root: "tracker".into(),
            executable: Some("explicit-bd".into()),
        };
        let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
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
        let adapter = Arc::new(BeadsAdapter::new(port).unwrap());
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
    pub fn reference(&self, id: &str) -> IssueRef {
        IssueRef {
            connection: "primary".into(),
            provider: Provider::Beads,
            scope: self.connection.scope().unwrap(),
            native: NativeIssueId::Local { id: id.into() },
        }
    }
    pub fn version(&self) {
        self.scope.push(Script::output(envelope(
            serde_json::json!({"version":"1.4.0","build":"fixture"}),
        )));
    }
    pub fn states(&self) {
        self.scope.push(Script::output(envelope(
            serde_json::json!({"key":"status.custom","value":"needs-review:wip"}),
        )));
    }
    pub async fn call(&self, action: IssueAction) -> IssueCallOutcome {
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let request = IssueRequest {
            schema_version: 1,
            connection: "primary".into(),
            action,
        };
        let prepared = PreparedIssueRequest {
            schema_version: 1,
            run: RunId::new("run").unwrap(),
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
}
impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}
pub fn result(outcome: IssueCallOutcome) -> IssueResult {
    match outcome {
        IssueCallOutcome::Confirmed { result, .. } => *result,
        IssueCallOutcome::Sanitized { result, .. } => result.into_result(),
        _ => panic!("expected definitive native evidence"),
    }
}
pub fn envelope(data: serde_json::Value) -> String {
    serde_json::json!({"schema_version":1,"data":data}).to_string()
}
pub fn issue(id: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"title":"Native Beads issue","description":"**Markdown**\n\nBody.","status":"open","labels":["bug"],"assignee":"reader","issue_type":"task","priority":2})
}
