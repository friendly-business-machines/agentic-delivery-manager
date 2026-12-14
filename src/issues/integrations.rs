//! Explicit named adapter composition. No production adapter registry or default
//! provider is selected; embedders supply every configured implementation.
mod discovery;
use super::{budget::*, classification::*, http::*, process::*, *};
use crate::runner::{
    issue_execution::{IssueCallOutcome, IssueExecutor},
    issue_records::{PreparedIssueRequest, issue_digest},
    ports::PortFuture,
};
pub use discovery::{DiscoveryRead, UNSETTLED_DISCOVERY};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::Semaphore;
#[derive(Debug, Clone)]
pub struct IntegrationLimits {
    pub per_connection: usize,
    pub requests_per_operation: u16,
    pub operation_deadline: Duration,
    pub cancellation_grace: Duration,
}
impl Default for IntegrationLimits {
    fn default() -> Self {
        Self {
            per_connection: 4,
            requests_per_operation: 16,
            operation_deadline: Duration::from_secs(30),
            cancellation_grace: Duration::from_secs(5),
        }
    }
}
impl IntegrationLimits {
    pub fn validate(&self) -> Result<(), String> {
        if self.per_connection == 0
            || self.per_connection > Semaphore::MAX_PERMITS
            || self.requests_per_operation == 0
            || [self.operation_deadline, self.cancellation_grace]
                .iter()
                .any(|d| d.is_zero() || tokio::time::Instant::now().checked_add(*d).is_none())
        {
            return Err("provider integration limits must be positive and representable".into());
        }
        Ok(())
    }
}
pub trait TrackerAdapter: Send + Sync {
    fn provider(&self) -> Provider;
    fn call<'a>(&'a self, context: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome>;
    fn cancel(&self, _prepared: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn cancel_read(&self, _epoch: String, _read: String) -> PortFuture<'_, ()> {
        Box::pin(async { Err("discovery cancellation has no settlement evidence".into()) })
    }
}
/// Provider-ready data shared by workflow visits and pre-run discovery reads.
/// Discovery has its own native affinity and never fabricates a run or visit.
pub struct ProviderRequest {
    pub request: IssueRequest,
    pub connection_fingerprint: String,
    pub identity: NativeCallId,
}
pub struct TrackerContext<'a> {
    pub prepared: &'a ProviderRequest,
    pub connection: &'a TrackerConnection,
    pub credential: Option<&'a Secret>,
    pub budget: &'a OperationBudget,
}
pub struct ProviderHttpResponse {
    pub response: HttpResponse,
    pub context: ResponseContext,
}
pub struct ProviderProcessResponse {
    pub output: NativeOutput,
    pub context: ResponseContext,
}
pub enum ProviderFailure {
    Budget {
        operation: Operation,
        error: BudgetError,
    },
    Http {
        context: ResponseContext,
        error: HttpError,
    },
    Process {
        context: ResponseContext,
        error: ProcessError,
    },
}
impl ProviderFailure {
    pub fn outcome(self, redactor: &CredentialRedactor<'_>) -> IssueCallOutcome {
        match self {
            Self::Budget { operation, error } => {
                if error.prior_mutation {
                    uncertain(
                        "native request budget failed after a mutation grant; effect unresolved",
                        redactor,
                    )
                } else {
                    failure(
                        operation,
                        if error.kind == BudgetErrorKind::UndeclaredMutation {
                            ErrorKind::InvalidInput
                        } else {
                            ErrorKind::Limit
                        },
                        None,
                        error.to_string(),
                        false,
                        redactor,
                    )
                }
            }
            Self::Http { context, error } => transport_failure(context, error, redactor),
            Self::Process { context, error } => {
                if context.prior_mutation
                    || error.effect == ProcessEffect::MayHaveStarted
                        && !(error.kind == ProcessErrorKind::UnsupportedVersion
                            && context.role == RequestRole::Read
                            && error.quiescence == ScopeState::Stopped)
                {
                    uncertain(
                        "native tool call may have applied effects without an attributable result",
                        redactor,
                    )
                } else {
                    failure(
                        context.operation,
                        match error.kind {
                            ProcessErrorKind::UnsupportedVersion => ErrorKind::UnsupportedVersion,
                            ProcessErrorKind::Input => ErrorKind::InvalidInput,
                            ProcessErrorKind::OutputLimit | ProcessErrorKind::Deadline => {
                                ErrorKind::Limit
                            }
                            _ => ErrorKind::Transport,
                        },
                        None,
                        error.to_string(),
                        error.effect == ProcessEffect::MayHaveStarted,
                        redactor,
                    )
                }
            }
        }
    }
}
impl TrackerContext<'_> {
    pub fn redactor(&self) -> CredentialRedactor<'_> {
        CredentialRedactor::new(self.credential)
    }
    pub async fn http(
        &self,
        client: &HttpClient,
        request: HttpRequest,
        role: RequestRole,
    ) -> Result<ProviderHttpResponse, ProviderFailure> {
        let operation = self.prepared.request.action.operation();
        let context = ResponseContext {
            operation,
            role,
            prior_mutation: self.budget.prior_mutation(),
        };
        let expected =
            HttpScope::from_connection(&self.prepared.request.connection, self.connection)
                .map_err(|error| ProviderFailure::Http { context, error })?;
        if client.scope().fingerprint() != expected.fingerprint() {
            return Err(ProviderFailure::Http {
                context,
                error: HttpError::not_sent(HttpErrorKind::Destination),
            });
        }
        let secret = self.credential.ok_or(ProviderFailure::Http {
            context,
            error: HttpError::not_sent(HttpErrorKind::Authentication),
        })?;
        let grant = self
            .budget
            .grant(role)
            .map_err(|error| ProviderFailure::Budget { operation, error })?;
        let credentials = client.scope().credentials(secret);
        let response = tokio::time::timeout_at(
            self.budget.deadline(),
            client.execute(request, &credentials),
        )
        .await
        .unwrap_or_else(|_| Err(HttpError::possible(HttpErrorKind::Deadline)))
        .map_err(|error| ProviderFailure::Http {
            context: grant.context,
            error,
        })?;
        Ok(ProviderHttpResponse {
            response,
            context: grant.context,
        })
    }
    pub async fn process(
        &self,
        port: &NativeProcessPort,
        args: NativeArgs,
        role: RequestRole,
    ) -> Result<ProviderProcessResponse, ProviderFailure> {
        let operation = self.prepared.request.action.operation();
        let context = ResponseContext {
            operation,
            role,
            prior_mutation: self.budget.prior_mutation(),
        };
        if port.connection() != self.connection {
            return Err(ProviderFailure::Process {
                context,
                error: ProcessError::not_started(ProcessErrorKind::Input),
            });
        }
        let grant = self
            .budget
            .grant(role)
            .map_err(|error| ProviderFailure::Budget { operation, error })?;
        let id = self.prepared.identity.with_sequence(grant.sequence);
        let output = tokio::time::timeout_at(self.budget.deadline(), port.execute(id, args))
            .await
            .unwrap_or_else(|_| Err(ProcessError::possible(ProcessErrorKind::Deadline)))
            .map_err(|error| ProviderFailure::Process {
                context: grant.context,
                error,
            })?;
        Ok(ProviderProcessResponse {
            output,
            context: grant.context,
        })
    }
}
pub type ConfiguredAdapters = BTreeMap<String, (TrackerConnection, Arc<dyn TrackerAdapter>)>;
struct Binding {
    connection: TrackerConnection,
    adapter: Arc<dyn TrackerAdapter>,
    capacity: Arc<Semaphore>,
}
pub struct TrackerIntegrations {
    bindings: BTreeMap<String, Binding>,
    limits: IntegrationLimits,
}
impl TrackerIntegrations {
    pub fn new(adapters: ConfiguredAdapters, limits: IntegrationLimits) -> Result<Self, String> {
        limits.validate()?;
        let mut bindings = BTreeMap::new();
        for (name, (connection, adapter)) in adapters {
            validate_connection_name(&name)?;
            connection.validate()?;
            if adapter.provider() != connection.provider() {
                return Err("configured tracker adapter does not match its frozen provider".into());
            }
            bindings.insert(
                name,
                Binding {
                    connection,
                    adapter,
                    capacity: Arc::new(Semaphore::new(limits.per_connection)),
                },
            );
        }
        Ok(Self { bindings, limits })
    }
}
impl IssueExecutor for TrackerIntegrations {
    fn execute<'a>(
        &'a self,
        prepared: &'a PreparedIssueRequest,
        connection: &'a TrackerConnection,
        credential: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            let operation = prepared.request.action.operation();
            let redactor = CredentialRedactor::new(credential);
            let Some(binding) = self.bindings.get(&prepared.request.connection) else {
                return Ok(failure(
                    operation,
                    ErrorKind::InvalidInput,
                    None,
                    "no explicitly configured adapter for this named connection".into(),
                    false,
                    &redactor,
                ));
            };
            if binding.connection != *connection
                || prepared.schema_version != 1
                || prepared.request.action.target().is_some_and(|target| {
                    target.provider != connection.provider()
                        || !connection.scope().is_ok_and(|scope| target.scope == scope)
                })
                || prepared.request.validate().is_err()
                || prepared.request_fingerprint != issue_digest(&prepared.request)?
                || prepared.connection_fingerprint != issue_digest(connection)?
                || redactor.check_request(&prepared.request).is_err()
            {
                return Ok(failure(
                    operation,
                    ErrorKind::InvalidInput,
                    None,
                    "provider execution does not match frozen request/connection evidence".into(),
                    false,
                    &redactor,
                ));
            }
            let deadline = tokio::time::Instant::now()
                .checked_add(self.limits.operation_deadline)
                .ok_or("provider deadline is no longer representable")?;
            let permit =
                tokio::time::timeout_at(deadline, binding.capacity.clone().acquire_owned()).await;
            let Ok(Ok(_permit)) = permit else {
                return Ok(failure(
                    operation,
                    ErrorKind::Limit,
                    None,
                    "connection capacity wait exceeded operation deadline".into(),
                    false,
                    &redactor,
                ));
            };
            let budget =
                OperationBudget::new(operation, self.limits.requests_per_operation, deadline)?;
            let provider_request = ProviderRequest {
                request: prepared.request.clone(),
                connection_fingerprint: prepared.connection_fingerprint.clone(),
                identity: NativeCallId::Workflow {
                    run: prepared.run.to_string(),
                    visit: prepared.visit.to_string(),
                    operation: prepared.operation.to_string(),
                    sequence: 0,
                },
            };
            let outcome = tokio::time::timeout_at(
                deadline,
                binding.adapter.call(TrackerContext {
                    prepared: &provider_request,
                    connection,
                    credential,
                    budget: &budget,
                }),
            )
            .await;
            match outcome {
                Ok(Ok(result)) => {
                    if matches!(result, IssueCallOutcome::Uncertain { .. }) {
                        let _ = tokio::time::timeout(
                            self.limits.cancellation_grace,
                            binding.adapter.cancel(prepared.clone()),
                        )
                        .await;
                    }
                    Ok(result)
                }
                Ok(Err(_)) | Err(_) => {
                    let _ = tokio::time::timeout(
                        self.limits.cancellation_grace,
                        binding.adapter.cancel(prepared.clone()),
                    )
                    .await;
                    Ok(uncertain(
                        "provider execution failed or timed out without complete attributable evidence",
                        &redactor,
                    ))
                }
            }
        })
    }
    fn cancel(&self, prepared: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async move {
            if let Some(binding) = self.bindings.get(&prepared.request.connection)
                && prepared.connection_fingerprint == issue_digest(&binding.connection)?
                && prepared.request_fingerprint == issue_digest(&prepared.request)?
            {
                let _ = tokio::time::timeout(
                    self.limits.cancellation_grace,
                    binding.adapter.cancel(prepared),
                )
                .await;
            }
            Ok(())
        })
    }
}
