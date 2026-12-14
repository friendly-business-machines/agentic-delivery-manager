use agentic_delivery_manager::{
    issues::{
        classification::*,
        http::{fake::FakeHttpBackend, *},
        integrations::*,
        process::{
            fake::{FakeProcessScope, Script as ProcessScript},
            *,
        },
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
        atomic::{AtomicUsize, Ordering},
    },
};
fn config() -> TrackerConnection {
    TrackerConnection::Github {
        api_base: "https://example.invalid/api".into(),
        repository: "owner/repo".into(),
        credential_env: "TOKEN_REF".into(),
    }
}
fn prepared(connection: &TrackerConnection) -> PreparedIssueRequest {
    let request = IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: IssueAction::List {
            query: IssueQuery::default(),
        },
    };
    PreparedIssueRequest {
        schema_version: 1,
        run: RunId::new("run").unwrap(),
        visit: VisitId::new("visit-8").unwrap(),
        operation: OperationId::new("operation-13").unwrap(),
        request_fingerprint: issue_digest(&request).unwrap(),
        connection_fingerprint: issue_digest(connection).unwrap(),
        request,
        binding_snapshot: None,
    }
}
struct CountAdapter(AtomicUsize);
impl TrackerAdapter for CountAdapter {
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(
        &'a self,
        ctx: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'a, IssueCallOutcome> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            Ok(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::Permission,
                None,
                "fixture".into(),
                false,
                &ctx.redactor(),
            ))
        })
    }
}
#[tokio::test]
async fn changed_or_forged_frozen_requests_are_rejected_before_any_adapter_call() {
    let adapter = Arc::new(CountAdapter(AtomicUsize::new(0)));
    let integrations = TrackerIntegrations::new(
        BTreeMap::from([(
            "primary".into(),
            (config(), adapter.clone() as Arc<dyn TrackerAdapter>),
        )]),
        IntegrationLimits::default(),
    )
    .unwrap();
    let secret = Secret::new("secret-value".into()).unwrap();
    let mut requests = vec![prepared(&config()); 4];
    requests[0].connection_fingerprint = "foreign".into();
    requests[1].request_fingerprint = "foreign".into();
    requests[2].request.action = IssueAction::Get {
        issue: IssueRef {
            connection: "primary".into(),
            provider: Provider::Github,
            scope: IssueScope::Repository {
                owner: "another".into(),
                repository: "repo".into(),
            },
            native: NativeIssueId::Number {
                number: 12,
                api_id: None,
            },
        },
    };
    requests[2].request_fingerprint = issue_digest(&requests[2].request).unwrap();
    requests[3].request.connection = "not-configured".into();
    requests[3].request_fingerprint = issue_digest(&requests[3].request).unwrap();
    for request in requests {
        let IssueCallOutcome::Sanitized {
            result,
            external_started,
        } = integrations
            .execute(&request, &config(), Some(&secret))
            .await
            .unwrap()
        else {
            panic!()
        };
        assert!(!external_started);
        assert_eq!(
            result.result().error.as_ref().unwrap().kind,
            ErrorKind::InvalidInput
        );
    }
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}
struct ForeignClient(HttpClient);
impl TrackerAdapter for ForeignClient {
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(
        &'a self,
        ctx: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            let request =
                HttpRequest::new(HttpMethod::Get, self.0.scope().endpoint(&[], &[]).unwrap());
            let error = ctx
                .http(&self.0, request, RequestRole::Read)
                .await
                .err()
                .unwrap();
            Ok(error.outcome(&ctx.redactor()))
        })
    }
}
#[tokio::test]
async fn a_client_bound_to_another_named_destination_never_receives_the_call_credential() {
    let fake = Arc::new(FakeHttpBackend::default());
    let client = HttpClient::with_backend(
        HttpScope::from_connection("foreign-name", &config()).unwrap(),
        HttpLimits::default(),
        fake.clone(),
    )
    .unwrap();
    let adapter = Arc::new(ForeignClient(client));
    let integrations = TrackerIntegrations::new(
        BTreeMap::from([(
            "primary".into(),
            (config(), adapter as Arc<dyn TrackerAdapter>),
        )]),
        IntegrationLimits::default(),
    )
    .unwrap();
    let secret = Secret::new("secret-value".into()).unwrap();
    let IssueCallOutcome::Sanitized { result, .. } = integrations
        .execute(&prepared(&config()), &config(), Some(&secret))
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        result.result().error.as_ref().unwrap().kind,
        ErrorKind::InvalidInput
    );
    assert!(fake.calls().is_empty());
}
struct NativeReads(Arc<NativeProcessPort>);
impl TrackerAdapter for NativeReads {
    fn provider(&self) -> Provider {
        Provider::Beads
    }
    fn call<'a>(
        &'a self,
        ctx: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            for _ in 0..3 {
                if let Err(error) = ctx
                    .process(
                        &self.0,
                        NativeArgs::new()
                            .word("list")
                            .unwrap()
                            .flag("--json")
                            .unwrap(),
                        RequestRole::Read,
                    )
                    .await
                {
                    return Ok(error.outcome(&ctx.redactor()));
                }
            }
            panic!("third metadata read must be refused")
        })
    }
}
#[tokio::test]
async fn native_subcalls_share_request_limits_and_stable_run_visit_operation_identity() {
    let root = tempfile::tempdir().unwrap();
    let connection = TrackerConnection::Beads {
        root: ".".into(),
        executable: None,
    };
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    scope.push(ProcessScript::output("[]"));
    scope.push(ProcessScript::output("[]"));
    let port = Arc::new(
        NativeProcessPort::new(
            &connection,
            cap_std::fs::Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap(),
            NativeEnvironment::new(BTreeMap::new()).unwrap(),
            Some(scope.clone()),
            ProcessLimits::default(),
        )
        .unwrap(),
    );
    let adapter = Arc::new(NativeReads(port));
    let integrations = TrackerIntegrations::new(
        BTreeMap::from([(
            "primary".into(),
            (connection.clone(), adapter as Arc<dyn TrackerAdapter>),
        )]),
        IntegrationLimits {
            requests_per_operation: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let IssueCallOutcome::Sanitized { result, .. } = integrations
        .execute(&prepared(&connection), &connection, None)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        result.result().error.as_ref().unwrap().kind,
        ErrorKind::Limit
    );
    let calls = scope.calls();
    assert_eq!(calls.len(), 2);
    for (sequence, call) in calls.iter().enumerate() {
        assert_eq!(
            call.id,
            NativeCallId::Workflow {
                run: "run".into(),
                visit: "visit-8".into(),
                operation: "operation-13".into(),
                sequence: u16::try_from(sequence).unwrap()
            }
        );
    }
}
