//! Frozen-byte resource preparation. No original source path is opened, no script
//! is invoked, and v1 files acquire no inferred executable bits. Secure no-follow
//! materialization currently requires the Unix descriptor-relative backend.
use super::contracts::{self, Sha256Digest};
use crate::{
    model::{Node, Skill},
    runner::records::{FrozenRun, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
#[cfg(unix)]
mod unix;
pub const RESOURCE_DIRECTORY: &str = "adapter-resources-v1";
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathHost {
    Unix,
    Windows,
}
impl PathHost {
    pub fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}
#[derive(Debug, Clone)]
pub struct MaterializationLimits {
    pub bytes: usize,
    pub files: usize,
    pub entries: usize,
    pub metadata_bytes: usize,
    pub bundles: usize,
    pub path_bytes: usize,
    pub depth: usize,
    pub manifest_bytes: usize,
}
impl Default for MaterializationLimits {
    fn default() -> Self {
        Self {
            bytes: 64 * 1024 * 1024,
            files: 10_000,
            entries: 20_000,
            metadata_bytes: 4 * 1024 * 1024,
            bundles: 128,
            path_bytes: 4096,
            depth: 128,
            manifest_bytes: 1024 * 1024,
        }
    }
}
impl MaterializationLimits {
    fn validate(&self) -> Result<()> {
        if [
            self.bytes,
            self.files,
            self.entries,
            self.metadata_bytes,
            self.bundles,
            self.path_bytes,
            self.depth,
            self.manifest_bytes,
        ]
        .iter()
        .any(|n| *n == 0 || *n > i32::MAX as usize)
            || self.depth > 128
        {
            return Err(
                "materialization bounds must be positive and representable; maximum depth is 128"
                    .into(),
            );
        }
        Ok(())
    }
}
/// Host-specific path validation is pure and does not normalize captured identities.
pub fn resource_path(
    path: &str,
    host: PathHost,
    limits: &MaterializationLimits,
) -> Result<Vec<String>> {
    limits.validate()?;
    if path.is_empty()
        || path.len() > limits.path_bytes
        || path.contains('\0')
        || path.starts_with('/')
    {
        return Err("invalid or excessive frozen resource path".into());
    }
    let parts: Vec<_> = path.split('/').map(str::to_owned).collect();
    if parts.len() > limits.depth || parts.iter().any(|p| p.is_empty() || p == "." || p == "..") {
        return Err("frozen resource path is not strictly contained".into());
    }
    if host == PathHost::Windows
        && parts.iter().any(|part| {
            let stem = part.split('.').next().unwrap().to_ascii_uppercase();
            part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
                || part.chars().any(|c| c < ' ')
                || part.ends_with(['.', ' '])
                || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
                || (stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        })
    {
        return Err("captured path is unrepresentable on the selected host".into());
    }
    Ok(parts)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    host: PathHost,
    selection: Sha256Digest,
    bundles: BTreeMap<String, Sha256Digest>,
    bytes: usize,
    files: usize,
    entries: usize,
    metadata_bytes: usize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MaterializedSkill {
    pub name: String,
    pub digest: Sha256Digest,
    pub skill_file: PathBuf,
}
#[derive(Clone)]
pub struct MaterializedSkills {
    root: PathBuf,
    skills: Arc<BTreeMap<String, Arc<Skill>>>,
    manifest: Manifest,
    limits: MaterializationLimits,
    #[cfg(unix)]
    anchor: Arc<unix::Anchor>,
}
impl MaterializedSkills {
    pub fn directory(&self) -> &Path {
        &self.root
    }
    pub fn selection_digest(&self) -> &Sha256Digest {
        &self.manifest.selection
    }
    pub fn selection(&self, names: &[String]) -> Result<Vec<MaterializedSkill>> {
        if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
            return Err("duplicate selected skill name".into());
        }
        names
            .iter()
            .map(|name| {
                let digest = self
                    .manifest
                    .bundles
                    .get(name)
                    .ok_or("skill was not in frozen workflow selection")?;
                Ok(MaterializedSkill {
                    name: name.clone(),
                    digest: digest.clone(),
                    skill_file: self.root.join(digest.as_str()).join("SKILL.md"),
                })
            })
            .collect()
    }
    pub async fn verify(&self) -> Result<()> {
        let copy = self.clone();
        tokio::task::spawn_blocking(move || copy.verify_sync())
            .await
            .map_err(|_| "resource verification worker failed")?
    }
    fn verify_sync(&self) -> Result<()> {
        #[cfg(unix)]
        {
            self.anchor.verify_path(&self.root)?;
            unix::verify(&self.anchor, &self.skills, &self.manifest, &self.limits)
        }
        #[cfg(not(unix))]
        {
            let _ = (&self.skills, &self.limits);
            Err("secure no-follow resource backend unavailable on this host".into())
        }
    }
}
fn charge_entry(
    entries: &mut usize,
    metadata: &mut usize,
    path_bytes: usize,
    limits: &MaterializationLimits,
) -> Result<()> {
    *entries = entries
        .checked_add(1)
        .ok_or("resource entry count overflow")?;
    *metadata = metadata
        .checked_add(path_bytes)
        .ok_or("resource path metadata overflow")?;
    if *entries > limits.entries || *metadata > limits.metadata_bytes {
        return Err("resource entry/path-metadata storage bound exceeded".into());
    }
    Ok(())
}
fn manifest(
    root: &Path,
    skills: &BTreeMap<String, Arc<Skill>>,
    host: PathHost,
    limits: &MaterializationLimits,
) -> Result<Manifest> {
    limits.validate()?;
    if !root.is_absolute() || root.to_str().is_none_or(|p| p.contains('\0')) {
        return Err("resource root must be an absolute UTF-8 path".into());
    }
    if skills.len() > limits.bundles {
        return Err("selected skill bundle bound exceeded".into());
    }
    let mut bytes = 0usize;
    let mut files = 0usize;
    let mut bundles = BTreeMap::new();
    let mut entries = 0usize;
    let mut metadata_bytes = 0usize;
    charge_entry(
        &mut entries,
        &mut metadata_bytes,
        "manifest.json".len(),
        limits,
    )?;
    for (name, skill) in skills {
        if name != &skill.name || name.trim().is_empty() || !skill.files.contains_key("SKILL.md") {
            return Err("frozen skill identity or SKILL.md missing".into());
        }
        charge_entry(&mut entries, &mut metadata_bytes, 64, limits)?;
        let mut directories = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for (path, content) in &skill.files {
            let parts = resource_path(path, host, limits)?;
            if root
                .to_str()
                .unwrap()
                .len()
                .checked_add(RESOURCE_DIRECTORY.len() + 66)
                .and_then(|n| n.checked_add(path.len()))
                .is_none_or(|n| n > limits.path_bytes)
            {
                return Err("absolute materialized path bound exceeded".into());
            }
            for prefix in 1..parts.len() {
                let parent = parts[..prefix].join("/");
                if skill.files.contains_key(&parent) {
                    return Err("frozen file/directory path collision".into());
                }
                if directories.insert(parent.clone()) {
                    charge_entry(&mut entries, &mut metadata_bytes, 65 + parent.len(), limits)?;
                }
            }
            charge_entry(&mut entries, &mut metadata_bytes, 65 + path.len(), limits)?;
            let identity = if host == PathHost::Windows {
                path.to_uppercase()
            } else {
                path.clone()
            };
            if !identities.insert(identity) {
                return Err("frozen paths collide on the selected host".into());
            }
            bytes = bytes
                .checked_add(content.len())
                .ok_or("resource bytes overflow")?;
            files = files.checked_add(1).ok_or("resource files overflow")?;
            if bytes > limits.bytes || files > limits.files {
                return Err("selected frozen resource storage bound exceeded".into());
            }
        }
        bundles.insert(name.clone(), contracts::digest(skill)?);
    }
    Ok(Manifest {
        version: 1,
        host,
        selection: contracts::digest(skills)?,
        bundles,
        bytes,
        files,
        entries,
        metadata_bytes,
    })
}
pub async fn materialize(
    root: &Path,
    skills: BTreeMap<String, Arc<Skill>>,
    host: PathHost,
    limits: MaterializationLimits,
) -> Result<MaterializedSkills> {
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        let manifest = manifest(&root, &skills, host, &limits)?;
        if host != PathHost::native() {
            return Err("secure materialization backend unavailable for selected host".into());
        }
        let encoded = crate::run_store::encode(&manifest)?;
        if encoded.len() > limits.manifest_bytes {
            return Err("resource manifest bound exceeded".into());
        }
        #[cfg(unix)]
        {
            let (path, anchor) = unix::prepare(&root, &skills, &manifest, &limits, &encoded)?;
            let result = MaterializedSkills {
                root: path,
                skills: Arc::new(skills),
                manifest,
                limits,
                anchor: Arc::new(anchor),
            };
            result.verify_sync()?;
            Ok(result)
        }
        #[cfg(not(unix))]
        {
            let _ = &encoded;
            Err("secure no-follow resource backend unavailable on this host".into())
        }
    })
    .await
    .map_err(|_| "resource preparation worker failed")?
}
pub(crate) fn workflow_selection_digest(header: &FrozenRun) -> Result<Sha256Digest> {
    let mut selected: BTreeMap<&str, &Skill> = BTreeMap::new();
    for node in &header.graph().nodes {
        if let Node::Agent { agent, .. } = node {
            for name in &header.factory.agents[agent].skills {
                selected.entry(name).or_insert(&header.factory.skills[name]);
            }
        }
    }
    contracts::digest(&selected)
}

pub async fn materialize_workflow(
    root: &Path,
    header: &FrozenRun,
    limits: MaterializationLimits,
) -> Result<MaterializedSkills> {
    header.validate()?;
    let mut selected = BTreeMap::new();
    for node in &header.graph().nodes {
        if let Node::Agent { agent, .. } = node {
            for name in &header.factory.agents[agent].skills {
                selected
                    .entry(name.clone())
                    .or_insert_with(|| Arc::new(header.factory.skills[name].clone()));
            }
        }
    }
    materialize(root, selected, PathHost::native(), limits).await
}
