use agentic_delivery_manager::{
    issues::{
        http::{fake::*, *},
        integrations::*,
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
pub const TOKEN: &str = "explicit-fake-provider-token-0123456789";
pub struct Fixture {
    pub config: TrackerConnection,
    pub fake: Arc<FakeHttpBackend>,
    pub integrations: TrackerIntegrations,
    sequence: AtomicU64,
}
impl Fixture {
    pub fn new(
        config: TrackerConnection,
        adapter: impl FnOnce(Arc<HttpClient>) -> Arc<dyn TrackerAdapter>,
    ) -> Self {
        let fake = Arc::new(FakeHttpBackend::default());
        let client = Arc::new(
            HttpClient::with_backend(
                HttpScope::from_connection("primary", &config).unwrap(),
                HttpLimits::default(),
                fake.clone(),
            )
            .unwrap(),
        );
        let integration = adapter(client);
        let integrations = TrackerIntegrations::new(
            BTreeMap::from([("primary".into(), (config.clone(), integration))]),
            IntegrationLimits::default(),
        )
        .unwrap();
        Self {
            config,
            fake,
            integrations,
            sequence: AtomicU64::new(0),
        }
    }
    pub fn reference(&self, number: u64) -> IssueRef {
        IssueRef {
            connection: "primary".into(),
            provider: self.config.provider(),
            scope: self.config.scope().unwrap(),
            native: NativeIssueId::Number {
                number,
                api_id: None,
            },
        }
    }
    pub fn json(&self, status: u16, value: serde_json::Value) {
        self.fake.push(Script::json(status, &value.to_string()));
    }
    pub fn linked(&self, value: serde_json::Value, link: &str) {
        self.fake.push(Script::Response {
            status: 200,
            headers: vec![("link".into(), link.into())],
            body: vec![BodyEvent::Chunk(value.to_string().into_bytes())],
        });
    }
    pub async fn call(&self, action: IssueAction) -> IssueCallOutcome {
        let n = self.sequence.fetch_add(1, Ordering::SeqCst);
        let request = IssueRequest {
            schema_version: 1,
            connection: "primary".into(),
            action,
        };
        let prepared = PreparedIssueRequest {
            schema_version: 1,
            run: RunId::new("http-provider-run").unwrap(),
            visit: VisitId::new(format!("visit-{n}")).unwrap(),
            operation: OperationId::new(format!("operation-{n}")).unwrap(),
            request_fingerprint: issue_digest(&request).unwrap(),
            connection_fingerprint: issue_digest(&self.config).unwrap(),
            request,
            binding_snapshot: None,
        };
        let secret = Secret::new(TOKEN.into()).unwrap();
        self.integrations
            .execute(&prepared, &self.config, Some(&secret))
            .await
            .unwrap()
    }
}
pub fn result(outcome: IssueCallOutcome) -> IssueResult {
    let value = match outcome {
        IssueCallOutcome::Confirmed { result, .. } => *result,
        IssueCallOutcome::Sanitized { result, .. } => result.into_result(),
        IssueCallOutcome::Uncertain { reason } => {
            panic!("unexpected uncertain fake response: {reason}")
        }
    };
    value.validate().unwrap();
    value
}
