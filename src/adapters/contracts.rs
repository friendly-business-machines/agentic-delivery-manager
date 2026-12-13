//! Canonical, nonsecret launch bindings and epoch-independent operation identity.
//! These constructors do not inspect the host or authorize external effects.
use crate::{
    model::SessionPolicy,
    runner::{
        ports::{DispatchRequest, OperationKey, RequestKind},
        records::{Result, VisitId},
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fmt,
    io::Write,
    path::{Component, PathBuf},
};

/// A checked lowercase SHA-256 digest, serialized without implementation-specific maps.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sha256Digest(String);
impl Sha256Digest {
    pub fn bytes(bytes: &[u8]) -> Self {
        Self(hex(Sha256::digest(bytes)))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Sha256Digest {
    type Error = String;
    fn try_from(value: String) -> Result<Self> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("expected a lowercase SHA-256 digest".into());
        }
        Ok(Self(value))
    }
}
impl From<Sha256Digest> for String {
    fn from(value: Sha256Digest) -> Self {
        value.0
    }
}
impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
struct DigestWriter(Sha256);
impl Write for DigestWriter {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0.update(buffer);
        Ok(buffer.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
/// Struct fields and ordered collections give deterministic serialization. Streaming
/// avoids making another large JSON buffer for captured binary skill resources.
pub(crate) fn digest(value: &impl Serialize) -> Result<Sha256Digest> {
    let mut writer = DigestWriter(Sha256::new());
    serde_json::to_writer(&mut writer, value).map_err(|_| "cannot encode binding")?;
    Ok(Sha256Digest(hex(writer.0.finalize())))
}
fn nonblank(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains('\0')
}

/// The identity is supplied and later verified by the prepared host binding.
/// An absolute path alone is not proof against directory replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryBinding {
    pub path: PathBuf,
    pub identity: String,
}
impl DirectoryBinding {
    pub fn validate(&self) -> Result<()> {
        if !self.path.is_absolute()
            || self.path.to_str().is_none_or(|p| !nonblank(p))
            || self
                .path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            || !nonblank(&self.identity)
        {
            return Err("invalid absolute working-directory binding".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutableBinding {
    pub path: PathBuf,
    pub content: Sha256Digest,
    pub version: String,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelBinding {
    pub provider: String,
    pub model: String,
}

/// Only nonsecret profile facts belong here. Credential/environment **references**
/// name an embedding-host configuration, never contain resolved credential values.
/// Validation is structural; actual host identity and authority checks are separate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchBinding {
    pub version: u32,
    pub project: String,
    pub environment: String,
    pub factory_fingerprint: Sha256Digest,
    pub directory: DirectoryBinding,
    pub adapter: String,
    pub profile: String,
    pub executable: ExecutableBinding,
    pub model: Option<ModelBinding>,
    pub tools: BTreeSet<String>,
    pub authority: String,
    pub scope_profile: String,
    pub credential_reference: Option<String>,
    pub environment_reference: String,
}
impl LaunchBinding {
    pub fn validate(&self) -> Result<()> {
        self.directory.validate()?;
        if self.version != 1
            || [
                &self.project,
                &self.environment,
                &self.adapter,
                &self.profile,
                &self.executable.version,
                &self.authority,
                &self.scope_profile,
                &self.environment_reference,
            ]
            .iter()
            .any(|s| !nonblank(s))
            || !self.executable.path.is_absolute()
            || self.executable.path.to_str().is_none_or(|p| !nonblank(p))
            || self
                .executable
                .path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            || self.tools.iter().any(|tool| !nonblank(tool))
            || self
                .credential_reference
                .as_deref()
                .is_some_and(|s| !nonblank(s))
            || self
                .model
                .as_ref()
                .is_some_and(|m| !nonblank(&m.provider) || !nonblank(&m.model))
        {
            return Err("invalid nonsecret launch binding".into());
        }
        Ok(())
    }
    pub fn digest(&self) -> Result<Sha256Digest> {
        self.validate()?;
        digest(self)
    }
}

#[derive(Serialize)]
struct Payload<'a> {
    version: u32,
    key: &'a OperationKey,
    visit: &'a VisitId,
    node: &'a str,
    context: &'a crate::runner::records::VisitContext,
    lineage: &'a [crate::runner::records::Branch],
    kind: &'a RequestKind,
    launch: &'a LaunchBinding,
}
fn request_digest(request: &DispatchRequest, launch: &LaunchBinding) -> Result<Sha256Digest> {
    launch.validate()?;
    if request.epoch == 0
        || !nonblank(&request.node)
        || request
            .lineage
            .iter()
            .any(|b| !nonblank(&b.fork) || !nonblank(&b.entry))
        || request.lineage.iter().collect::<BTreeSet<_>>().len() != request.lineage.len()
    {
        return Err("invalid dispatch identity".into());
    }
    match &request.kind {
        RequestKind::Agent {
            agent,
            harness,
            instructions,
            outcomes,
            skills,
            policy,
            ..
        } => {
            if !nonblank(agent)
                || harness != &launch.adapter
                || !nonblank(instructions)
                || outcomes.is_empty()
                || outcomes.iter().any(|s| !nonblank(s))
                || outcomes.iter().collect::<BTreeSet<_>>().len() != outcomes.len()
                || (*policy == SessionPolicy::ReuseTask && request.context.task.is_none())
                || skills
                    .iter()
                    .any(|(name, skill)| name != &skill.name || !nonblank(name))
                || launch.model.is_none()
            {
                return Err("invalid agent dispatch binding".into());
            }
        }
        RequestKind::Issue { .. } => return Err("issue dispatch requires its explicit issue integration, not a native agent/command binding".into()),
        RequestKind::Command { argv } => {
            if launch.adapter != "command"
                || argv.is_empty()
                || !nonblank(&argv[0])
                || argv.iter().any(|a| a.contains('\0'))
            {
                return Err("invalid command dispatch binding".into());
            }
        }
    }
    digest(&Payload {
        version: 1,
        key: &request.key,
        visit: &request.visit,
        node: &request.node,
        context: &request.context,
        lineage: &request.lineage,
        kind: &request.kind,
        launch,
    })
}

/// Checked request fingerprint and current controller ownership. The epoch is not
/// hashed into the immutable payload. No method on this record launches work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationBinding {
    version: u32,
    key: OperationKey,
    visit: VisitId,
    request_digest: Sha256Digest,
    launch_digest: Sha256Digest,
    epoch: u64,
}
impl OperationBinding {
    pub fn bind(request: &DispatchRequest, launch: &LaunchBinding) -> Result<Self> {
        Ok(Self {
            version: 1,
            key: request.key.clone(),
            visit: request.visit.clone(),
            request_digest: request_digest(request, launch)?,
            launch_digest: launch.digest()?,
            epoch: request.epoch,
        })
    }
    pub fn verify(&self, request: &DispatchRequest, launch: &LaunchBinding) -> Result<()> {
        if self.version != 1
            || self.epoch == 0
            || self.key != request.key
            || self.visit != request.visit
            || self.request_digest != request_digest(request, launch)?
            || self.launch_digest != launch.digest()?
        {
            return Err("immutable operation binding changed".into());
        }
        Ok(())
    }
    /// Validate before changing ownership; failure leaves the previous binding intact.
    pub fn reattach(&self, request: &DispatchRequest, launch: &LaunchBinding) -> Result<Self> {
        self.verify(request, launch)?;
        if request.epoch <= self.epoch {
            return Err("replacement epoch must increase".into());
        }
        let mut replacement = self.clone();
        replacement.epoch = request.epoch;
        Ok(replacement)
    }
    /// Native facts from an earlier controller epoch can remain valid for the
    /// same immutable attempt; ownership is checked separately before mutation.
    pub fn same_payload(&self, other: &Self) -> bool {
        self.version == 1
            && other.version == 1
            && self.epoch > 0
            && other.epoch > 0
            && self.key == other.key
            && self.visit == other.visit
            && self.request_digest == other.request_digest
            && self.launch_digest == other.launch_digest
    }
    pub fn key(&self) -> &OperationKey {
        &self.key
    }
    pub fn visit(&self) -> &VisitId {
        &self.visit
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn request_digest(&self) -> &Sha256Digest {
        &self.request_digest
    }
    pub fn launch_digest(&self) -> &Sha256Digest {
        &self.launch_digest
    }
}
