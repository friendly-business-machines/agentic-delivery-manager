//! Explicit direct issue execution. This module supplies no production registry,
//! process/HTTP transport, harness configuration, or implicit provider fallback.
use super::{issue_records::*, ports::*, records::Result};
use crate::issues::*;
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

/// Resolve/check before persisting a prepared request. Run this synchronous
/// credential seam on a bounded preparation worker, not the coordinator thread.
/// This authorization contains a live secret and must never enter stored records.
pub struct IssueAuthorization {
    connection: TrackerConnection,
    request_fingerprint: String,
    secret: Option<Secret>,
}
impl IssueAuthorization {
    pub fn resolve(
        request: &IssueRequest,
        connection: &TrackerConnection,
        credentials: &dyn CredentialPort,
    ) -> Result<Self> {
        let secret = resolve_credentials(connection, credentials).map_err(|e| e.to_string())?;
        Self::from_secret(request, connection, secret)
    }
    pub(crate) fn from_secret(
        request: &IssueRequest,
        connection: &TrackerConnection,
        secret: Option<Secret>,
    ) -> Result<Self> {
        CredentialRedactor::new(secret.iter()).check_request(request)?;
        request.validate()?;
        connection.validate()?;
        if serde_json::to_vec(request)
            .map_err(|_| "cannot measure issue request")?
            .len()
            > 1024 * 1024
        {
            return Err("issue request exceeds the concrete request bound".into());
        }
        Ok(Self {
            connection: connection.clone(),
            request_fingerprint: issue_digest(request)?,
            secret,
        })
    }
}
impl fmt::Debug for IssueAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueAuthorization")
            .field("credential", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

/// Cloneable dispatch metadata shares ONE consuming send capability. Cloning an
/// execution request cannot duplicate the store's non-cloneable release permit.
/// Secret values are neither serializable nor part of request equality/debug.
#[derive(Clone)]
pub struct IssueDispatch {
    prepared: PreparedIssueRequest,
    connection: TrackerConnection,
    secret: Option<Arc<Secret>>,
    permit: Arc<Mutex<Option<IssueReleasePermit>>>,
}
impl IssueDispatch {
    pub fn new(permit: IssueReleasePermit, authorization: IssueAuthorization) -> Result<Self> {
        let prepared = permit.prepared();
        if prepared.request_fingerprint != authorization.request_fingerprint
            || prepared.connection_fingerprint != issue_digest(&authorization.connection)?
        {
            return Err(
                "issue authorization does not match the released request/destination".into(),
            );
        }
        Ok(Self {
            prepared: prepared.clone(),
            connection: authorization.connection,
            secret: authorization.secret.map(Arc::new),
            permit: Arc::new(Mutex::new(Some(permit))),
        })
    }
    pub fn prepared(&self) -> &PreparedIssueRequest {
        &self.prepared
    }
    fn consume(&self) -> Result<IssueReleasePermit> {
        self.permit
            .lock()
            .map_err(|_| "issue send capability is unavailable")?
            .take()
            .ok_or_else(|| "issue send capability was already consumed; inspect instead".into())
    }
}
impl PartialEq for IssueDispatch {
    fn eq(&self, other: &Self) -> bool {
        self.prepared == other.prepared && self.connection == other.connection
    }
}
impl fmt::Debug for IssueDispatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueDispatch")
            .field("operation", &self.prepared.operation)
            .field("request_fingerprint", &self.prepared.request_fingerprint)
            .field("credential", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

/// Raw typed provider evidence, deliberately not Debug/Serialize. The mux scrubs
/// it with this call's actual credential before exposing execution evidence.
pub enum IssueCallOutcome {
    Sanitized {
        result: Box<SanitizedIssueResult>,
        external_started: bool,
    },
    Confirmed {
        result: Box<IssueResult>,
        external_started: bool,
    },
    Uncertain {
        reason: String,
    },
}
/// An explicitly supplied integration performs at most one logical mutation.
/// Cancellation requests stop the local tracked scope, not undo remote effects.
pub trait IssueExecutor: Send + Sync {
    fn execute<'a>(
        &'a self,
        request: &'a PreparedIssueRequest,
        connection: &'a TrackerConnection,
        credential: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome>;
    fn cancel(&self, _request: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
#[derive(Clone)]
struct CachedCall {
    prepared: PreparedIssueRequest,
    evidence: Evidence,
}

/// Construct explicitly with one issue executor and, optionally, an existing
/// agent/command executor. There is intentionally no Default or live registry.
pub struct IssueExecutionMux {
    issues: Arc<dyn IssueExecutor>,
    delegate: Option<Arc<dyn ExecutionPort>>,
    credentials: Arc<dyn CredentialPort>,
    bindings: Arc<dyn super::issue_bindings::IssueBindingPort>,
    workspace: Option<Arc<dyn super::issue_files::IssueWorkspacePort>>,
    preparation_limits: super::issue_files::IssuePreparationLimits,
    publication_deadline: std::time::Duration,
    calls: Arc<Mutex<BTreeMap<OperationKey, CachedCall>>>,
}
impl IssueExecutionMux {
    pub fn new(issues: Arc<dyn IssueExecutor>, delegate: Option<Arc<dyn ExecutionPort>>) -> Self {
        Self {
            issues,
            delegate,
            credentials: Arc::new(NoCredentials),
            bindings: Arc::new(super::issue_bindings::NoIssueBindings),
            workspace: None,
            preparation_limits: super::issue_files::IssuePreparationLimits::default(),
            publication_deadline: std::time::Duration::from_secs(30),
            calls: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
    pub fn with_credentials(mut self, credentials: Arc<dyn CredentialPort>) -> Self {
        self.credentials = credentials;
        self
    }
    pub fn with_bindings(
        mut self,
        bindings: Arc<dyn super::issue_bindings::IssueBindingPort>,
    ) -> Self {
        self.bindings = bindings;
        self
    }
    pub fn with_workspace(
        mut self,
        workspace: Arc<dyn super::issue_files::IssueWorkspacePort>,
    ) -> Self {
        self.workspace = Some(workspace);
        self
    }
    pub fn with_preparation_limits(
        mut self,
        limits: super::issue_files::IssuePreparationLimits,
    ) -> Result<Self> {
        limits.validate()?;
        self.preparation_limits = limits;
        Ok(self)
    }
    pub fn with_publication_deadline(mut self, deadline: std::time::Duration) -> Result<Self> {
        if deadline.is_zero() || tokio::time::Instant::now().checked_add(deadline).is_none() {
            return Err("artifact deadline must be positive and representable".into());
        }
        self.publication_deadline = deadline;
        Ok(self)
    }
    fn key(request: &PreparedIssueRequest) -> OperationKey {
        OperationKey {
            run: request.run.clone(),
            operation: request.operation.clone(),
        }
    }
    fn cached(&self, prepared: &PreparedIssueRequest) -> Result<Option<Evidence>> {
        let calls = self
            .calls
            .lock()
            .map_err(|_| "issue evidence cache unavailable")?;
        calls
            .get(&Self::key(prepared))
            .map(|call| {
                if call.prepared != *prepared {
                    Err("conflicting issue dispatch identity".into())
                } else {
                    Ok(call.evidence.clone())
                }
            })
            .transpose()
    }
    fn cache(&self, prepared: &PreparedIssueRequest, evidence: Evidence) -> Result<()> {
        self.calls
            .lock()
            .map_err(|_| "issue evidence cache unavailable")?
            .insert(
                Self::key(prepared),
                CachedCall {
                    prepared: prepared.clone(),
                    evidence,
                },
            );
        Ok(())
    }
    async fn issue_start(&self, request: DispatchRequest) -> Result<Evidence> {
        let RequestKind::Issue { dispatch } = request.kind else {
            unreachable!()
        };
        let prepared = dispatch.prepared();
        if request.key != Self::key(prepared) || request.visit != prepared.visit {
            return Err("foreign issue dispatch identity".into());
        }
        // No native call on an identical redispatch, even while the first call
        // is pending. A missing cache never proves that the send did not occur.
        if let Some(known) = self.cached(prepared)? {
            return Ok(known);
        }
        let permit = dispatch.consume()?;
        let prepared = permit.into_prepared();
        self.cache(
            &prepared,
            Evidence::Unknown("released issue call has no attributable completion yet".into()),
        )?;
        let redactor = CredentialRedactor::new(dispatch.secret.iter().map(Arc::as_ref));
        let outcome = self
            .issues
            .execute(&prepared, &dispatch.connection, dispatch.secret.as_deref())
            .await;
        // Recheck even pre-sanitized adapter results with the actual call secret,
        // retaining prior redaction evidence. Never expose raw executor errors.
        let checked =
            |safe: ContractResult<SanitizedIssueResult>, external_started: bool| match safe {
                Ok(safe)
                    if serde_json::to_vec(safe.result())
                        .is_ok_and(|bytes| bytes.len() <= 8 * 1024 * 1024) =>
                {
                    if safe.result().operation != prepared.request.action.operation()
                        || safe.result().outcome == Outcome::Succeeded
                            && safe.result().operation.is_mutation()
                            && !external_started
                    {
                        Evidence::Unknown(
                            "issue completion contradicts its operation/start evidence".into(),
                        )
                    } else {
                        Evidence::IssueCompleted {
                            result: Box::new(safe),
                            external_started,
                        }
                    }
                }
                _ => Evidence::Unknown(
                    "issue result is invalid or exceeds the safe result bound; reconcile".into(),
                ),
            };
        let evidence = match outcome {
            Ok(IssueCallOutcome::Confirmed {
                result,
                external_started,
            }) => checked(redactor.result(&result), external_started),
            Ok(IssueCallOutcome::Sanitized {
                result,
                external_started,
            }) => checked(redactor.resanitize(*result), external_started),
            Ok(IssueCallOutcome::Uncertain { reason }) => Evidence::Unknown(
                redactor
                    .reason(&reason)
                    .map(SanitizedIssueReason::into_string)
                    .unwrap_or_else(|_| {
                        "issue uncertainty exceeds the safe diagnostic bound".into()
                    }),
            ),
            Err(_) => Evidence::Unknown(
                "issue executor returned an unclassified error; effect unknown".into(),
            ),
        };
        self.cache(&prepared, evidence.clone())?;
        Ok(evidence)
    }
}
impl ExecutionPort for IssueExecutionMux {
    fn publish_issue(
        &self,
        artifact: super::issue_files::IssueArtifact,
    ) -> super::issue_files::FileFuture<'_, String> {
        Box::pin(async move {
            let workspace = self
                .workspace
                .as_ref()
                .ok_or(super::issue_files::IssueFileError::NotConfigured)?;
            tokio::time::timeout(self.publication_deadline, workspace.publish(artifact))
                .await
                .map_err(|_| super::issue_files::IssueFileError::Deadline)?
        })
    }
    fn issue_binding(
        &self,
        activation: &super::issue_bindings::IssueBindingActivation,
    ) -> Result<Option<IssueRef>> {
        self.bindings.lookup(activation)
    }
    fn prepare_issue(
        &self,
        input: super::issue_preparation::IssuePreparationInput,
    ) -> PortFuture<'_, super::issue_preparation::IssuePreparation> {
        Box::pin(super::issue_preparation::prepare(
            input,
            self.credentials.clone(),
            self.workspace.clone(),
            self.preparation_limits.clone(),
        ))
    }
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        if matches!(request.kind, RequestKind::Issue { .. }) {
            Box::pin(self.issue_start(request))
        } else if let Some(delegate) = &self.delegate {
            // Preserve the delegate's synchronous admission-ticket capture.
            delegate.start(request, events)
        } else {
            Box::pin(async { Err("no agent/command executor configured".into()) })
        }
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        if let Err(error) = control.validate() {
            return Box::pin(async move { Err(error) });
        }
        let cached = self
            .calls
            .lock()
            .map_err(|_| "issue evidence cache unavailable".to_owned())
            .map(|calls| calls.get(&control.key).map(|call| call.evidence.clone()));
        match cached {
            Ok(Some(evidence)) => Box::pin(async move { Ok(evidence) }),
            Err(error) => Box::pin(async move { Err(error) }),
            Ok(None) => match &self.delegate {
                Some(delegate) => delegate.inspect(control),
                None => Box::pin(async { Err("no agent/command executor configured".into()) }),
            },
        }
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        if let RequestKind::Issue { dispatch } = &request.kind {
            self.inspect_issue(dispatch.prepared.clone())
        } else if let Some(delegate) = &self.delegate {
            delegate.reattach(request, events)
        } else {
            Box::pin(async { Err("no agent/command executor configured".into()) })
        }
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        if let Err(error) = control.validate() {
            return Box::pin(async move { Err(error) });
        }
        // Issue operations have one immutable send identity and never open a newer
        // continuation. Capture that identity before deferral, not a later key lookup.
        let captured = self
            .calls
            .lock()
            .map_err(|_| "issue evidence cache unavailable".to_owned())
            .map(|calls| calls.get(&control.key).cloned());
        match captured {
            Err(error) => Box::pin(async move { Err(error) }),
            Ok(None) => match &self.delegate {
                Some(delegate) => delegate.suspend(control),
                None => Box::pin(async { Err("no agent/command executor configured".into()) }),
            },
            Ok(Some(call)) => {
                let issues = self.issues.clone();
                let calls = self.calls.clone();
                Box::pin(async move {
                    if matches!(call.evidence, Evidence::IssueCompleted { .. }) {
                        return Ok(call.evidence);
                    }
                    let _ = issues.cancel(call.prepared.clone()).await;
                    Ok(calls
                        .lock()
                        .map_err(|_| "issue evidence cache unavailable")?
                        .get(&control.key)
                        .filter(|latest| latest.prepared == call.prepared)
                        .map(|latest| latest.evidence.clone())
                        .unwrap_or_else(|| {
                            Evidence::Unknown(
                                "captured issue call has no attributable completion; reconcile"
                                    .into(),
                            )
                        }))
                })
            }
        }
    }
    fn inspect_issue(&self, prepared: PreparedIssueRequest) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            Ok(self.cached(&prepared)?.unwrap_or_else(|| {
                Evidence::Unknown(
                    "no attributable issue completion; reconcile the released call".into(),
                )
            }))
        })
    }
    fn suspend_issue(&self, prepared: PreparedIssueRequest) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            if let Some(evidence @ Evidence::IssueCompleted { .. }) = self.cached(&prepared)? {
                return Ok(evidence);
            }
            // Native scopes must have bounded cancellation. Even successful local
            // cancellation cannot manufacture NeverStarted/Suspended evidence.
            let _ = self.issues.cancel(prepared.clone()).await;
            self.inspect_issue(prepared).await
        })
    }
    fn issue_result_recorded(&self, key: &OperationKey) {
        // The coordinator calls this only after result durability. Clear typed
        // payloads instead of retaining an unbounded in-memory result history.
        if let Ok(mut calls) = self.calls.lock() {
            calls.remove(key);
        }
    }
}
