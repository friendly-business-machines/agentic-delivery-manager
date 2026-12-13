//! Explicit, content-addressed operator policy. No prompt/skill/native question
//! is an input to these approvals. This is not a portable OS permission engine.
use super::contracts::{self, LaunchBinding, ModelBinding, Sha256Digest};
use crate::runner::records::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityProfile {
    pub version: u32,
    pub name: String,
    pub executables: BTreeMap<PathBuf, Sha256Digest>,
    pub directories: BTreeMap<PathBuf, String>,
    pub tools: BTreeSet<String>,
    pub models: BTreeSet<ModelBinding>,
    /// Explicitly approved model routes which do not require credentials.
    pub anonymous_models: BTreeSet<ModelBinding>,
    pub command_execution: bool,
    pub credential_references: BTreeMap<String, String>,
    pub environment_reference: String,
    pub environment_keys: BTreeSet<String>,
    pub credential_keys: BTreeSet<String>,
    pub scope_profile: String,
}
fn name(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains('\0')
}
fn env_key(value: &str) -> bool {
    name(value) && !value.contains('=')
}
impl AuthorityProfile {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || !name(&self.name)
            || self.executables.is_empty()
            || self.directories.is_empty()
            || !name(&self.environment_reference)
            || !name(&self.scope_profile)
            || self.tools.iter().any(|tool| !name(tool) || tool == "*")
            || self
                .models
                .iter()
                .any(|model| !name(&model.provider) || !name(&model.model))
            || !self.anonymous_models.is_subset(&self.models)
            || self
                .credential_references
                .iter()
                .any(|(reference, provider)| !name(reference) || !name(provider))
            || self
                .environment_keys
                .iter()
                .chain(&self.credential_keys)
                .any(|key| !env_key(key))
            || self
                .executables
                .keys()
                .chain(self.directories.keys())
                .any(|path| {
                    !path.is_absolute()
                        || path.to_str().is_none()
                        || path
                            .components()
                            .any(|p| matches!(p, std::path::Component::ParentDir))
                })
            || self.directories.values().any(|identity| !name(identity))
        {
            return Err("invalid explicit authority profile".into());
        }
        Ok(())
    }
    /// A display name is not policy identity: changing any approval changes this
    /// reference and therefore the launch/operation digest. No credential values.
    pub fn reference(&self) -> Result<String> {
        self.validate()?;
        Ok(format!("authority:sha256:{}", contracts::digest(self)?))
    }
    pub fn approve(&self, launch: &LaunchBinding) -> Result<()> {
        self.validate()?;
        launch.validate()?;
        if launch.authority != self.reference()?
            || self.executables.get(&launch.executable.path) != Some(&launch.executable.content)
            || self.directories.get(&launch.directory.path) != Some(&launch.directory.identity)
            || !launch.tools.is_subset(&self.tools)
            || launch.environment_reference != self.environment_reference
            || launch.scope_profile != self.scope_profile
        {
            return Err("launch exceeds or differs from explicit operator authority".into());
        }
        if launch.adapter == "command"
            && (launch.model.is_some() || !self.command_execution || !launch.tools.is_empty())
        {
            return Err("command authority is not granted".into());
        }
        if let Some(model) = &launch.model {
            if !self.models.contains(model) {
                return Err("model route is not authorized".into());
            }
            if launch.credential_reference.is_none() && !self.anonymous_models.contains(model) {
                return Err("explicit model credential reference required".into());
            }
        } else if launch.adapter != "command" || !self.command_execution || !launch.tools.is_empty()
        {
            return Err("command authority is not granted".into());
        }
        if let Some(reference) = &launch.credential_reference {
            let provider = launch
                .model
                .as_ref()
                .map(|m| m.provider.as_str())
                .unwrap_or("command");
            if self
                .credential_references
                .get(reference)
                .map(String::as_str)
                != Some(provider)
            {
                return Err("credential reference/provider is not authorized".into());
            }
        }
        Ok(())
    }
}
