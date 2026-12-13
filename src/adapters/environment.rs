//! Explicit reference-only environment/credential resolution. No inherited host
//! environment, login, installation, update, shell or permission UI is consulted.
use super::{
    authority::AuthorityProfile,
    contracts::LaunchBinding,
    preflight::PreparationVerifier,
    scope::{CredentialProvider, SecretEnvironment},
};
use crate::{
    model::Node,
    runner::{
        ports::PortFuture,
        records::{FrozenRun, Result},
    },
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
pub trait EnvironmentProvider: Send + Sync {
    /// Resolve only the configured reference. Values/errors are sensitive; this
    /// API never persists them or includes provider error text in diagnostics.
    fn resolve(&self, reference: String) -> PortFuture<'_, SecretEnvironment>;
}
#[derive(Debug, Clone)]
pub struct EnvironmentLimits {
    pub variables: usize,
    pub bytes: usize,
    pub deadline: Duration,
}
impl Default for EnvironmentLimits {
    fn default() -> Self {
        Self {
            variables: 128,
            bytes: 256 * 1024,
            deadline: Duration::from_secs(10),
        }
    }
}
impl EnvironmentLimits {
    fn validate(&self) -> Result<()> {
        if self.variables == 0
            || self.bytes == 0
            || self.deadline.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.deadline)
                .is_none()
        {
            return Err("invalid explicit environment bounds".into());
        }
        Ok(())
    }
}
/// Resolved values are memory-only and deliberately not serializable.
#[derive(Debug)]
pub struct ResolvedEnvironment {
    authority: String,
    environment: SecretEnvironment,
}
impl ResolvedEnvironment {
    pub fn authority_reference(&self) -> &str {
        &self.authority
    }
    pub fn into_environment(self) -> SecretEnvironment {
        self.environment
    }
}
pub struct EnvironmentPreparation {
    authorities: BTreeMap<String, AuthorityProfile>,
    environments: Arc<dyn EnvironmentProvider>,
    credentials: Option<Arc<dyn CredentialProvider>>,
    limits: EnvironmentLimits,
}
/// Native configuration and executable-loader hooks are not credential variables.
/// Managed Pi configuration keys are inserted by the adapter, never by this path.
pub(crate) fn customization(key: &str) -> bool {
    let normalized = key.to_ascii_uppercase();
    let key = normalized.as_str();
    key.starts_with("DYLD_")
        || key.starts_with("PI_")
        || key.starts_with("MCP_")
        || [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "LD_AUDIT",
            "NODE_OPTIONS",
            "NODE_PATH",
            "BASH_ENV",
            "ENV",
            "SHELLOPTS",
            "CDPATH",
            "PYTHONPATH",
            "PYTHONHOME",
            "PYTHONSTARTUP",
            "PERL5OPT",
            "RUBYOPT",
            "JAVA_TOOL_OPTIONS",
            "JDK_JAVA_OPTIONS",
            "DOTNET_STARTUP_HOOKS",
        ]
        .contains(&key)
}
impl EnvironmentPreparation {
    pub fn new(
        authorities: Vec<AuthorityProfile>,
        environments: Arc<dyn EnvironmentProvider>,
        credentials: Option<Arc<dyn CredentialProvider>>,
        limits: EnvironmentLimits,
    ) -> Result<Self> {
        limits.validate()?;
        let mut indexed = BTreeMap::new();
        for authority in authorities {
            let reference = authority.reference()?;
            if indexed.insert(reference, authority).is_some() {
                return Err("duplicate authority profile".into());
            }
        }
        if indexed.is_empty() {
            return Err("explicit authority profile required".into());
        }
        Ok(Self {
            authorities: indexed,
            environments,
            credentials,
            limits,
        })
    }
    pub fn authority(&self, reference: &str) -> Result<&AuthorityProfile> {
        self.authorities
            .get(reference)
            .ok_or_else(|| "explicit authority reference unavailable".into())
    }
    fn check(
        &self,
        values: &BTreeMap<String, String>,
        allowed: &std::collections::BTreeSet<String>,
    ) -> Result<()> {
        if values
            .keys()
            .any(|key| !allowed.contains(key) || customization(key))
        {
            return Err("unapproved environment key or executable customization rejected".into());
        }
        let folded: std::collections::BTreeSet<_> =
            values.keys().map(|key| key.to_ascii_uppercase()).collect();
        if folded.len() != values.len() {
            return Err("case-colliding environment keys rejected".into());
        }
        let bytes = values
            .iter()
            .try_fold(0usize, |sum, (key, value)| {
                sum.checked_add(key.len())
                    .and_then(|n| n.checked_add(value.len()))
                    .and_then(|n| n.checked_add(2))
            })
            .ok_or("environment size overflow")?;
        if values.len() > self.limits.variables || bytes > self.limits.bytes {
            return Err("explicit environment resource bound exceeded".into());
        }
        Ok(())
    }
    pub async fn resolve(&self, launch: &LaunchBinding) -> Result<ResolvedEnvironment> {
        self.limits.validate()?;
        let authority = self.authority(&launch.authority)?;
        authority.approve(launch)?;
        if launch.credential_reference.is_some() && self.credentials.is_none() {
            return Err("credential provider required for explicit reference".into());
        }
        tokio::time::timeout(self.limits.deadline, async {
            let mut values = self
                .environments
                .resolve(launch.environment_reference.clone())
                .await
                .map_err(|_| "explicit environment unavailable")?
                .into_values();
            self.check(&values, &authority.environment_keys)?;
            if let Some(reference) = &launch.credential_reference {
                let provider = launch
                    .model
                    .as_ref()
                    .map(|m| m.provider.clone())
                    .unwrap_or_else(|| "command".into());
                let secrets = self
                    .credentials
                    .as_ref()
                    .unwrap()
                    .resolve(reference.clone(), provider)
                    .await
                    .map_err(|_| "explicit model/command credentials unavailable")?
                    .into_values();
                self.check(&secrets, &authority.credential_keys)?;
                if secrets.is_empty() || secrets.values().any(|value| value.trim().is_empty()) {
                    return Err("explicit credential reference has no usable values".into());
                }
                if secrets.keys().any(|key| {
                    values
                        .keys()
                        .any(|existing| existing.eq_ignore_ascii_case(key))
                }) {
                    return Err("credential/environment key collision".into());
                }
                values.extend(secrets);
            }
            let allowed = authority
                .environment_keys
                .union(&authority.credential_keys)
                .cloned()
                .collect();
            self.check(&values, &allowed)?;
            Ok(ResolvedEnvironment {
                authority: launch.authority.clone(),
                environment: SecretEnvironment::new(values)?,
            })
        })
        .await
        .map_err(|_| "explicit credential/environment readiness deadline")?
    }
}
/// Composition for live preflight: credential/authority readiness is checked before
/// delegated host/resource checks. Both are repeated at admission; no permissive
/// host verifier or inherited environment is supplied.
pub struct EnvironmentVerifier {
    pub environments: Arc<EnvironmentPreparation>,
    pub host: Arc<dyn PreparationVerifier>,
}
impl PreparationVerifier for EnvironmentVerifier {
    fn verify(
        &self,
        header: Arc<FrozenRun>,
        node: Node,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ()> {
        Box::pin(async move {
            let _resolved = self.environments.resolve(&launch).await?;
            self.host.verify(header, node, launch).await
        })
    }
}
