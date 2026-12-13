use agentic_delivery_manager::{
    issues::{
        budget::*,
        classification::*,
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
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Semaphore;
const TOKEN: &str = "classification-token-0123456789";
fn config() -> TrackerConnection {
    TrackerConnection::Github {
        api_base: "https://example.invalid/api".into(),
        repository: "owner/repo".into(),
        credential_env: "TOKEN_REF".into(),
    }
}
fn prepared(index: u64, list: bool) -> PreparedIssueRequest {
    let request = IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: if list {
            IssueAction::List {
                query: IssueQuery::default(),
            }
        } else {
            IssueAction::Create {
                fields: CreateFields {
                    title: "title".into(),
                    description: None,
                    status: None,
                    labels: vec![],
                    assignees: vec![],
                    provider_fields: BTreeMap::new(),
                },
            }
        },
    };
    PreparedIssueRequest {
        schema_version: 1,
        run: RunId::new("run").unwrap(),
        visit: VisitId::new(format!("visit-{index}")).unwrap(),
        operation: OperationId::new(format!("operation-{index}")).unwrap(),
        request_fingerprint: issue_digest(&request).unwrap(),
        connection_fingerprint: issue_digest(&config()).unwrap(),
        request,
        binding_snapshot: None,
    }
}
async fn response(status: u16, body: &str) -> HttpResponse {
    let scope = HttpScope::from_connection("primary", &config()).unwrap();
    let fake = Arc::new(FakeHttpBackend::default());
    fake.push(Script::json(status, body));
    let client = HttpClient::with_backend(scope, HttpLimits::default(), fake).unwrap();
    let secret = Secret::new(TOKEN.into()).unwrap();
    client
        .execute(
            HttpRequest::new(HttpMethod::Post, client.scope().endpoint(&[], &[]).unwrap()),
            &client.scope().credentials(&secret),
        )
        .await
        .unwrap()
}
fn context(role: RequestRole, prior: bool) -> ResponseContext {
    ResponseContext {
        operation: if role == RequestRole::Mutation {
            Operation::Create
        } else {
            Operation::List
        },
        role,
        prior_mutation: prior,
    }
}
fn safe(outcome: IssueCallOutcome) -> SanitizedIssueResult {
    match outcome {
        IssueCallOutcome::Sanitized { result, .. } => *result,
        _ => panic!("not a definitive sanitized failure"),
    }
}
#[tokio::test]
async fn http_rejections_preserve_categories_redact_echoes_and_never_invent_empty_results() {
    let secret = Secret::new(TOKEN.into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    for (status, kind) in [
        (401, ErrorKind::Authentication),
        (403, ErrorKind::Permission),
        (404, ErrorKind::NotFoundOrInaccessible),
        (409, ErrorKind::Conflict),
        (429, ErrorKind::Throttled),
    ] {
        let response = response(
            status,
            &serde_json::json!({"message":format!("provider echoed {TOKEN}")}).to_string(),
        )
        .await;
        let HttpDecision::Finished(outcome) =
            classify_http(context(RequestRole::Mutation, false), &response, &redactor)
        else {
            panic!()
        };
        let result = safe(outcome);
        assert_eq!(result.result().error.as_ref().unwrap().kind, kind);
        assert!(result.redacted());
        assert!(
            !serde_json::to_string(result.result())
                .unwrap()
                .contains(TOKEN)
        );
        assert!(matches!(result.result().data, ResultData::None));
        if status == 404 {
            assert!(
                result
                    .result()
                    .error
                    .as_ref()
                    .unwrap()
                    .message
                    .contains("inaccessible")
            );
        }
        assert!(matches!(
            classify_http(context(RequestRole::Read, true), &response, &redactor),
            HttpDecision::Finished(IssueCallOutcome::Uncertain { .. })
        ));
    }
    assert!(matches!(
        classify_http(
            context(RequestRole::Read, false),
            &response(200, "{}").await,
            &redactor
        ),
        HttpDecision::Decode
    ));
    assert!(matches!(
        classify_http(
            context(RequestRole::Mutation, false),
            &response(503, "{}").await,
            &redactor
        ),
        HttpDecision::Finished(IssueCallOutcome::Uncertain { .. })
    ));
}
#[tokio::test]
async fn graphql_http_200_requires_no_errors_required_data_and_true_mutation_success() {
    let secret = Secret::new(TOKEN.into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    for body in [
        "{}",
        "{\"data\":null}",
        "{\"data\":{\"issueCreate\":{\"success\":false}}}",
        "{\"data\":{\"issueCreate\":{}}}",
        "{\"data\":{\"issueCreate\":{\"success\":true}},\"errors\":[{\"message\":\"partial\"}]}",
    ] {
        let outcome = graphql_data(
            context(RequestRole::Mutation, false),
            &response(200, body).await,
            Some("issueCreate"),
            &redactor,
        )
        .err()
        .unwrap();
        assert!(matches!(outcome, IssueCallOutcome::Uncertain { .. }));
    }
    let data = graphql_data(
        context(RequestRole::Mutation, false),
        &response(
            200,
            "{\"data\":{\"issueCreate\":{\"success\":true,\"issue\":{\"id\":\"native-id\"}}}}",
        )
        .await,
        Some("issueCreate"),
        &redactor,
    )
    .ok()
    .unwrap();
    assert_eq!(data["issueCreate"]["issue"]["id"], "native-id");
    let body=serde_json::json!({"data":null,"errors":[{"message":format!("auth failed {TOKEN}"),"extensions":{"code":"UNAUTHENTICATED"}}]}).to_string();
    let auth = safe(
        graphql_data(
            context(RequestRole::Mutation, false),
            &response(200, &body).await,
            Some("issueCreate"),
            &redactor,
        )
        .err()
        .unwrap(),
    );
    assert!(auth.redacted());
    assert_eq!(
        auth.result().error.as_ref().unwrap().kind,
        ErrorKind::Authentication
    );
    let partial = safe(
        graphql_data(
            context(RequestRole::Read, false),
            &response(
                200,
                "{\"data\":{\"issues\":[]},\"errors\":[{\"message\":\"partial query\"}]}",
            )
            .await,
            None,
            &redactor,
        )
        .err()
        .unwrap(),
    );
    assert_eq!(partial.result().outcome, Outcome::Failed);
    assert!(matches!(partial.result().data, ResultData::None));
}
#[test]
fn request_budgets_share_a_deadline_bound_metadata_reads_and_never_release_two_mutations() {
    let budget = OperationBudget::new(
        Operation::Create,
        3,
        tokio::time::Instant::now() + Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(budget.grant(RequestRole::Read).unwrap().sequence, 0);
    let write = budget.grant(RequestRole::Mutation).unwrap();
    assert!(!write.context.prior_mutation);
    assert_eq!(
        budget.grant(RequestRole::Mutation).unwrap_err().kind,
        BudgetErrorKind::SecondMutation
    );
    assert!(
        budget
            .grant(RequestRole::Read)
            .unwrap()
            .context
            .prior_mutation
    );
    assert_eq!(
        budget.grant(RequestRole::Read).unwrap_err().kind,
        BudgetErrorKind::Requests
    );
    let read = OperationBudget::new(
        Operation::List,
        16,
        tokio::time::Instant::now() + Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(
        read.grant(RequestRole::Mutation).unwrap_err().kind,
        BudgetErrorKind::UndeclaredMutation
    );
    let expired = OperationBudget::new(Operation::Get, 16, tokio::time::Instant::now()).unwrap();
    assert_eq!(
        expired.grant(RequestRole::Read).unwrap_err().kind,
        BudgetErrorKind::Deadline
    );
}
struct IoAdapter {
    http: HttpClient,
    attempts: usize,
    role: RequestRole,
}
impl TrackerAdapter for IoAdapter {
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(
        &'a self,
        ctx: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            for _ in 0..self.attempts {
                let request = HttpRequest::new(
                    HttpMethod::Post,
                    self.http.scope().endpoint(&[], &[]).unwrap(),
                );
                if let Err(error) = ctx.http(&self.http, request, self.role).await {
                    return Ok(error.outcome(&ctx.redactor()));
                }
            }
            Ok(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::Protocol,
                None,
                "fixture ended without native decoding".into(),
                true,
                &ctx.redactor(),
            ))
        })
    }
}
fn registry(
    adapter: Arc<dyn TrackerAdapter>,
    limits: IntegrationLimits,
) -> Arc<TrackerIntegrations> {
    Arc::new(
        TrackerIntegrations::new(
            BTreeMap::from([("primary".into(), (config(), adapter))]),
            limits,
        )
        .unwrap(),
    )
}
#[tokio::test]
async fn adapter_io_enforces_the_sixteen_request_ceiling_and_rejects_second_or_undeclared_writes() {
    for (attempts, role, list, expected_calls) in [
        (18, RequestRole::Read, false, 16),
        (2, RequestRole::Mutation, false, 1),
        (1, RequestRole::Mutation, true, 0),
    ] {
        let fake = Arc::new(FakeHttpBackend::default());
        for _ in 0..18 {
            fake.push(Script::json(200, "{}"));
        }
        let client = HttpClient::with_backend(
            HttpScope::from_connection("primary", &config()).unwrap(),
            HttpLimits::default(),
            fake.clone(),
        )
        .unwrap();
        let integrations = registry(
            Arc::new(IoAdapter {
                http: client,
                attempts,
                role,
            }),
            IntegrationLimits::default(),
        );
        let secret = Secret::new(TOKEN.into()).unwrap();
        let outcome = integrations
            .execute(&prepared(1, list), &config(), Some(&secret))
            .await
            .unwrap();
        assert_eq!(fake.calls().len(), expected_calls);
        if role == RequestRole::Mutation && !list {
            assert!(matches!(outcome, IssueCallOutcome::Uncertain { .. }));
        } else {
            let result = safe(outcome);
            assert_eq!(result.result().outcome, Outcome::Failed);
        }
    }
}
struct GateAdapter {
    gate: Arc<Semaphore>,
    started: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
    cancel_stalls: bool,
}
struct Active<'a>(&'a AtomicUsize);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl TrackerAdapter for GateAdapter {
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(
        &'a self,
        ctx: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.started.fetch_add(1, Ordering::SeqCst);
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(active, Ordering::SeqCst);
            let _active = Active(&self.active);
            self.gate.acquire().await.unwrap().forget();
            Ok(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::Permission,
                None,
                "fixture rejection".into(),
                false,
                &ctx.redactor(),
            ))
        })
    }
    fn cancel(
        &self,
        _: PreparedIssueRequest,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<'_, ()> {
        Box::pin(async move {
            if self.cancel_stalls {
                std::future::pending().await
            } else {
                Ok(())
            }
        })
    }
}
async fn spin(predicate: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
fn launch(
    registry: Arc<TrackerIntegrations>,
    index: u64,
) -> tokio::task::JoinHandle<IssueCallOutcome> {
    tokio::spawn(async move {
        let secret = Secret::new(TOKEN.into()).unwrap();
        registry
            .execute(&prepared(index, false), &config(), Some(&secret))
            .await
            .unwrap()
    })
}
#[tokio::test]
async fn per_connection_capacity_is_four_and_queued_operations_are_not_dropped() {
    let adapter = Arc::new(GateAdapter {
        gate: Arc::new(Semaphore::new(0)),
        started: AtomicUsize::new(0),
        active: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        cancel_stalls: false,
    });
    let integrations = registry(adapter.clone(), IntegrationLimits::default());
    let tasks: Vec<_> = (0..7).map(|i| launch(integrations.clone(), i)).collect();
    spin(|| adapter.started.load(Ordering::SeqCst) == 4).await;
    assert_eq!(adapter.peak.load(Ordering::SeqCst), 4);
    adapter.gate.add_permits(7);
    for task in tasks {
        safe(task.await.unwrap());
    }
    assert_eq!(adapter.started.load(Ordering::SeqCst), 7);
    assert!(adapter.peak.load(Ordering::SeqCst) <= 4);
}
#[tokio::test]
async fn operation_deadlines_cover_capacity_wait_and_cancellation_is_bounded_without_native_retry()
{
    let adapter = Arc::new(GateAdapter {
        gate: Arc::new(Semaphore::new(0)),
        started: AtomicUsize::new(0),
        active: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        cancel_stalls: true,
    });
    let integrations = registry(
        adapter.clone(),
        IntegrationLimits {
            per_connection: 1,
            operation_deadline: Duration::from_millis(30),
            cancellation_grace: Duration::from_millis(100),
            ..Default::default()
        },
    );
    let first = launch(integrations.clone(), 1);
    spin(|| adapter.started.load(Ordering::SeqCst) == 1).await;
    let second = launch(integrations.clone(), 2);
    let outcome = second.await.unwrap();
    assert_eq!(
        safe(outcome).result().error.as_ref().unwrap().kind,
        ErrorKind::Limit
    );
    assert!(matches!(
        first.await.unwrap(),
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(adapter.started.load(Ordering::SeqCst), 1);
}
#[test]
fn previously_sanitized_diagnostics_are_rechecked_and_keep_redaction_evidence_when_bounded() {
    let secret = Secret::new(TOKEN.into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    let outcome = failure(
        Operation::Get,
        ErrorKind::Permission,
        None,
        format!("{} {TOKEN}", "x".repeat(100000)),
        true,
        &redactor,
    );
    let result = safe(outcome);
    assert!(result.result().error.as_ref().unwrap().message.len() <= 64 * 1024);
    assert!(result.redacted());
    let checked = redactor.resanitize(result).unwrap();
    assert!(checked.redacted());
    assert!(
        !serde_json::to_string(checked.result())
            .unwrap()
            .contains(TOKEN)
    );
}
