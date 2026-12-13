//! Explicit, bounded access-only subscription leases. Never refresh or modify the
//! source login. This is not an unattended OAuth refresh implementation.
use crate::{
    adapters::scope::{CredentialProvider, SecretEnvironment},
    run_store,
    runner::{ports::PortFuture, records::Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub const CARRIER: &str = "ADM_PI_OAUTH";
pub const PROVIDER: &str = "openai-codex";
pub const MIN_VALIDITY: Duration = Duration::from_secs(15 * 60);
const MAX_BYTES: usize = 128 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccessLease {
    #[serde(rename = "type")]
    kind: String,
    access: String,
    refresh: String,
    expires: u64,
}
impl std::fmt::Debug for AccessLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessLease([redacted])")
    }
}
impl AccessLease {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err("subscription lease exceeds bound".into());
        }
        let lease: Self =
            run_store::decode(bytes).map_err(|_| "invalid subscription access lease")?;
        lease.shape()?;
        Ok(lease)
    }
    fn shape(&self) -> Result<()> {
        if self.kind != "oauth"
            || self.access.trim().is_empty()
            || self.access.len() > 32 * 1024
            || self.access.contains('\0')
            || !self.refresh.is_empty()
            || self.expires == 0
        {
            return Err(
                "subscription lease must contain access only, never a refresh grant".into(),
            );
        }
        Ok(())
    }
    pub(crate) fn fresh(&self) -> Result<()> {
        self.shape()?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "subscription lease clock unavailable")?
            .as_millis();
        if u128::from(self.expires) < now + MIN_VALIDITY.as_millis() {
            return Err(
                "subscription lease has insufficient validity; no refresh/login permitted".into(),
            );
        }
        Ok(())
    }
    pub(crate) fn native(&self) -> Result<Vec<u8>> {
        self.shape()?;
        run_store::encode(&BTreeMap::from([(PROVIDER, self)]))
    }
}
pub(crate) fn validate_native(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err("private subscription auth exceeds bound".into());
    }
    let value: serde_json::Value =
        run_store::decode(bytes).map_err(|_| "invalid private subscription auth")?;
    if value == serde_json::json!({}) {
        return Ok(());
    }
    let obj = value
        .as_object()
        .ok_or("invalid private subscription auth")?;
    if obj.len() != 1 {
        return Err("private subscription auth contains another provider".into());
    }
    let lease = obj
        .get(PROVIDER)
        .ok_or("private subscription provider mismatch")?;
    AccessLease::parse(&run_store::encode(lease)?)?;
    Ok(())
}
/// Pure construction; resolving the explicitly named reference reads only that
/// private source file. Other providers and refresh tokens are never returned.
pub struct FileAccessProvider {
    reference: String,
    path: PathBuf,
}
impl std::fmt::Debug for FileAccessProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileAccessProvider([explicit reference])")
    }
}
impl FileAccessProvider {
    pub fn new(reference: String, path: PathBuf) -> Result<Self> {
        if reference.trim().is_empty() || !path.is_absolute() {
            return Err("explicit absolute subscription credential reference required".into());
        }
        Ok(Self { reference, path })
    }
}
#[cfg(unix)]
fn source_parent(path: &Path) -> Result<(std::os::fd::OwnedFd, &std::ffi::OsStr)> {
    use rustix::fs::{self, Mode, OFlags};
    use std::path::Component;
    if !path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::RootDir | Component::Normal(_)))
    {
        return Err("subscription source requires an absolute no-follow path".into());
    }
    let name = path
        .file_name()
        .ok_or("subscription source filename missing")?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut parent =
        fs::open("/", flags, Mode::empty()).map_err(|_| "subscription source unavailable")?;
    for part in path
        .parent()
        .ok_or("subscription source parent missing")?
        .components()
    {
        if let Component::Normal(name) = part {
            // Each lookup is relative to the directory already opened, never a
            // full pathname that could follow an ancestor swapped after checking.
            parent = fs::openat(&parent, name, flags, Mode::empty())
                .map_err(|_| "subscription source unavailable")?;
        }
    }
    Ok((parent, name))
}
#[cfg(unix)]
fn read(path: &Path) -> Result<AccessLease> {
    let (parent, name) = source_parent(path)?;
    read_at(&parent, name)
}
#[cfg(unix)]
fn read_at(parent: &std::os::fd::OwnedFd, name: &std::ffi::OsStr) -> Result<AccessLease> {
    use rustix::fs::{self, Mode, OFlags};
    use std::{io::Read, os::unix::fs::MetadataExt};
    let file = std::fs::File::from(
        fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| "subscription source unavailable")?,
    );
    let before = file
        .metadata()
        .map_err(|_| "subscription source unavailable")?;
    if !before.is_file()
        || before.mode() & 0o7777 != 0o600
        || before.nlink() != 1
        || before.uid() != rustix::process::geteuid().as_raw()
        || before.len() > MAX_BYTES as u64
    {
        return Err("subscription source must be private, owned, regular and single-link".into());
    }
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "subscription source unavailable")?;
    let after = file
        .metadata()
        .map_err(|_| "subscription source unavailable")?;
    if bytes.len() > MAX_BYTES
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err("subscription source changed during read".into());
    }
    let source: serde_json::Value =
        run_store::decode(&bytes).map_err(|_| "invalid subscription source")?;
    let selected = source
        .get(PROVIDER)
        .and_then(serde_json::Value::as_object)
        .ok_or("approved subscription login unavailable")?;
    if selected.get("type").and_then(serde_json::Value::as_str) != Some("oauth") {
        return Err("approved subscription login is not OAuth".into());
    }
    let lease = AccessLease {
        kind: "oauth".into(),
        access: selected
            .get("access")
            .and_then(serde_json::Value::as_str)
            .ok_or("subscription access unavailable")?
            .to_owned(),
        refresh: String::new(),
        expires: selected
            .get("expires")
            .and_then(serde_json::Value::as_u64)
            .ok_or("subscription expiry unavailable")?,
    };
    lease.fresh()?;
    Ok(lease)
}
#[cfg(not(unix))]
fn read(_: &Path) -> Result<AccessLease> {
    Err("secure subscription source reader unavailable on this host".into())
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn retained_source_parent_cannot_be_redirected_by_parent_or_ancestor_replacement() {
        for replace_parent in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let ancestor = root.join("approved");
            let parent = ancestor.join("parent");
            let other = root.join("other");
            fs::create_dir_all(&parent).unwrap();
            fs::create_dir_all(other.join("parent")).unwrap();
            let expires = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis()
                + 3_600_000;
            for (directory, token) in [
                (&parent, "SYNTHETIC-APPROVED"),
                (&other, "SYNTHETIC-REDIRECTED"),
                (&other.join("parent"), "SYNTHETIC-REDIRECTED"),
            ] {
                let file = directory.join("auth.json");
                fs::write(&file, serde_json::to_vec(&serde_json::json!({PROVIDER:{"type":"oauth","access":token,"refresh":"DO-NOT-COPY","expires":expires}})).unwrap()).unwrap();
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
            }
            let path = parent.join("auth.json");
            let (retained, name) = source_parent(&path).unwrap();
            // Exact former race window: the parent is resolved, but the final
            // source file has not been opened. Redirect either the immediate
            // parent or an earlier ancestor, without scheduler-dependent loops.
            let replaced = if replace_parent { &parent } else { &ancestor };
            fs::rename(replaced, root.join("parked")).unwrap();
            symlink(&other, replaced).unwrap();
            let lease = read_at(&retained, name).unwrap();
            assert_eq!(lease.access, "SYNTHETIC-APPROVED");
            assert!(lease.refresh.is_empty());
            assert!(
                read(&path).is_err(),
                "a new resolution must refuse the symlink"
            );
        }
    }
}
impl CredentialProvider for FileAccessProvider {
    fn resolve(&self, reference: String, provider: String) -> PortFuture<'_, SecretEnvironment> {
        Box::pin(async move {
            if reference != self.reference || provider != PROVIDER {
                return Err("unapproved subscription credential reference/provider".into());
            }
            let path = self.path.clone();
            let lease = tokio::task::spawn_blocking(move || read(&path))
                .await
                .map_err(|_| "subscription source worker failed")??;
            let text = String::from_utf8(run_store::encode(&lease)?)
                .map_err(|_| "subscription lease encoding failed")?;
            SecretEnvironment::new(BTreeMap::from([(CARRIER.into(), text)]))
        })
    }
}
