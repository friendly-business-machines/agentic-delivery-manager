//! Trusted embedding seams. There is deliberately no default execution-scope provider.
//! Implementations must supervise all work their launch profile can create; a PID
//! check alone does not satisfy this contract. They must retain stop authority when
//! a calling future is dropped and reconcile their own native identities on reopen.
use super::contracts::{LaunchBinding, OperationBinding, Sha256Digest};
use crate::runner::{ports::PortFuture, records::Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, path::PathBuf};

/// Secret values are deliberately neither serializable nor included in Debug.
/// This is not a redactor for arbitrary text produced by a model or child.
pub struct SecretEnvironment(BTreeMap<String, String>);
impl SecretEnvironment {
    pub fn new(values: BTreeMap<String, String>) -> Result<Self> {
        if values
            .iter()
            .any(|(k, v)| k.is_empty() || k.contains(['=', '\0']) || v.contains('\0'))
        {
            return Err("invalid child environment".into());
        }
        Ok(Self(values))
    }
    /// Only the trusted process launcher should consume these values. Clear the
    /// inherited environment before applying them; never put them in argv or logs.
    pub fn into_values(self) -> BTreeMap<String, String> {
        self.0
    }
}
impl fmt::Debug for SecretEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretEnvironment([redacted])")
    }
}
pub trait CredentialProvider: Send + Sync {
    /// Resolve only this explicitly requested reference, never install/login or
    /// print credentials. Returned errors must be safe for normal diagnostics.
    fn resolve(&self, reference: String, provider: String) -> PortFuture<'_, SecretEnvironment>;
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeProfile {
    pub version: u32,
    pub name: String,
    pub hosts: std::collections::BTreeSet<String>,
    pub stable_identity: bool,
    pub admission_fence: bool,
    pub managed_descendants: bool,
    pub quiescence_evidence: bool,
    pub independent_stop: bool,
}
impl ScopeProfile {
    pub fn require(&self, name: &str, host: &str) -> Result<()> {
        if self.version != 1
            || self.name.trim().is_empty()
            || self.name != name
            || !self.hosts.contains(host)
            || !self.stable_identity
            || !self.admission_fence
            || !self.managed_descendants
            || !self.quiescence_evidence
            || !self.independent_stop
        {
            return Err(
                "execution-scope profile unavailable or lacks required lifecycle proof".into(),
            );
        }
        Ok(())
    }
}
/// Attributable scope instance. Providers must also verify native generation (not
/// merely PID equality) when using this reference to attach, observe or terminate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeReference {
    pub version: u32,
    pub instance: String,
    pub native_generation: String,
    pub operation: crate::runner::ports::OperationKey,
    pub request_digest: Sha256Digest,
}
impl ScopeReference {
    pub fn verify(&self, binding: &OperationBinding) -> Result<()> {
        if self.version != 1
            || self.instance.trim().is_empty()
            || self.native_generation.trim().is_empty()
            || &self.operation != binding.key()
            || &self.request_digest != binding.request_digest()
        {
            return Err("scope instance does not match operation binding".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    content = "detail",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ScopeState {
    /// Authoritative proof that this scope never admitted operation work and its
    /// future admission is closed. Stronger than merely observing an idle process.
    NeverAdmitted,
    Active,
    /// All managed work is settled AND no queued/autonomous admission can occur.
    /// Continuation capability is separate from this observation.
    Quiescent {
        continuable: bool,
    },
    Unknown(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeObservation {
    pub scope: ScopeReference,
    pub state: ScopeState,
}
pub struct SpawnSpec {
    /// Exact child argv[0], separate from the approved resolved executable path.
    pub argv0: String,
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub directory: PathBuf,
    pub environment: SecretEnvironment,
}
impl fmt::Debug for SpawnSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Arguments can contain prompts, and directories can contain task data.
        f.write_str("SpawnSpec([private launch data])")
    }
}
/// The provider creates/pipes this process inside its scope. The operation service
/// takes ownership of I/O; the provider retains independent scope stop/inspection.
pub struct ScopedChild {
    pub scope: ScopeReference,
    pub child: tokio::process::Child,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnFailure {
    NeverLaunched,
    Uncertain,
}
impl From<String> for SpawnFailure {
    fn from(_: String) -> Self {
        Self::Uncertain
    }
}
impl From<&str> for SpawnFailure {
    fn from(_: &str) -> Self {
        Self::Uncertain
    }
}
impl From<SpawnFailure> for String {
    fn from(error: SpawnFailure) -> Self {
        match error {
            SpawnFailure::NeverLaunched => "scoped executable definitively did not launch",
            SpawnFailure::Uncertain => {
                "scoped spawn acceptance uncertain; inspect original operation"
            }
        }
        .into()
    }
}
pub type SpawnFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = std::result::Result<ScopedChild, SpawnFailure>>
            + Send
            + 'a,
    >,
>;
pub trait ExecutionScope: Send + Sync {
    /// Pure declared capability metadata, not a platform setup/probe operation.
    fn profile(&self) -> ScopeProfile;
    /// Register an owned scope before effects, with an independently inspectable
    /// reference. Preparing it must not start operation work.
    fn prepare(
        &self,
        binding: OperationBinding,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference>;
    /// Refuse closed/stale admission and honor the exact requested executable,
    /// argv (including argv0), environment and cwd. No inserted shell, retries or
    /// inherited secrets. Return NeverLaunched ONLY for definitive no-execution
    /// proof; ambiguous errors must remain Uncertain, never guessed launch failure.
    fn spawn(&self, scope: ScopeReference, spec: SpawnSpec) -> SpawnFuture<'_>;
    /// This closes future operation work, not just the current client channel.
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation>;
    /// Native inspection must preserve Unknown when evidence is insufficient.
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation>;
    /// Independent of a potentially stalled start/inspect client future.
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation>;
}
