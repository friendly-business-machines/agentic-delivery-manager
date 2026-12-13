use super::*;
use crate::runner::issue_results::IssueResultRecord;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    hash::BuildHasher,
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};

pub const MAX_ISSUE_ARTIFACT_BYTES: usize = 8 * 1024 * 1024;
/// Exact immutable receipt projection. Construct only from a result that the
/// caller has already committed; an existing file is never execution evidence.
#[derive(Clone)]
pub struct IssueArtifact {
    path: String,
    bytes: Vec<u8>,
    digest: String,
    reservation: Vec<u8>,
}
impl IssueArtifact {
    pub fn from_record(record: &IssueResultRecord) -> Result<Self> {
        let path = record
            .artifact
            .as_ref()
            .ok_or("issue result has no artifact")?
            .path
            .clone();
        validate_issue_path(&path, false)?;
        record.receipt.result.validate()?;
        if record.receipt.schema_version != 1 {
            return Err("unsupported issue artifact receipt".into());
        }
        let bytes = record.bytes()?;
        if bytes.len() > MAX_ISSUE_ARTIFACT_BYTES {
            return Err("issue artifact exceeds byte bound".into());
        }
        let digest = record.fingerprint()?;
        #[derive(Serialize)]
        struct Reservation<'a> {
            schema_version: u32,
            run: &'a super::super::records::RunId,
            visit: &'a super::super::records::VisitId,
            operation: &'a super::super::records::OperationId,
            digest: &'a str,
        }
        let reservation = serde_json::to_vec(&Reservation {
            schema_version: 1,
            run: &record.receipt.run,
            visit: &record.receipt.visit,
            operation: &record.receipt.operation,
            digest: &digest,
        })
        .map_err(|_| "cannot encode artifact reservation")?;
        Ok(Self {
            path,
            bytes,
            digest,
            reservation,
        })
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn reservation_name(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or("");
        let hash = Sha256::digest(name.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        format!(".adm-issue-{hash}.reservation")
    }
}
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
fn sync_dir(dir: &Dir) -> std::result::Result<(), IssueFileError> {
    // Directory capabilities may use O_PATH on Linux, which cannot be fsynced.
    // Reopen the same directory relative to its capability with readable access.
    use cap_fs_ext::OpenOptionsMaybeDirExt;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .follow(FollowSymlinks::No)
        .maybe_dir(true);
    dir.open_with(".", &options)
        .map_err(|_| IssueFileError::Publication)?
        .sync_all()
        .map_err(|_| IssueFileError::Publication)
}
impl DirectoryWorkspace {
    fn output_parent(root: &Dir, path: &str) -> std::result::Result<(Dir, String), IssueFileError> {
        validate_issue_path(path, false).map_err(|_| IssueFileError::UnsafePath)?;
        let mut parts: Vec<_> = path.split('/').filter(|p| *p != ".").collect();
        let name = parts.pop().ok_or(IssueFileError::UnsafePath)?;
        if name.starts_with(".adm-issue-") {
            return Err(IssueFileError::UnsafePath);
        }
        let mut parent = root.try_clone().map_err(|_| IssueFileError::Unavailable)?;
        for part in parts {
            match parent.create_dir(part) {
                Ok(()) => sync_dir(&parent)?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(IssueFileError::Publication),
            }
            parent = parent
                .open_dir_nofollow(part)
                .map_err(|_| IssueFileError::UnsafePath)?;
        }
        Ok((parent, name.into()))
    }
    fn check_existing(
        parent: &Dir,
        name: &str,
        bytes: &[u8],
    ) -> std::result::Result<bool, IssueFileError> {
        match parent.symlink_metadata(name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(IssueFileError::UnsafePath);
                }
                if !meta.is_file() {
                    return Err(IssueFileError::NotRegular);
                }
                if meta.len() != bytes.len() as u64 {
                    return Err(IssueFileError::Collision);
                }
                if Self::read_relative(parent, name, bytes.len().max(1))? != bytes {
                    return Err(IssueFileError::Collision);
                }
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(IssueFileError::Unavailable),
        }
    }
    /// No rename-overwrite: hard-link a fully written same-directory temporary
    /// file into an absent destination, then verify and sync. Unsupported filesystems
    /// fail closed. Existing bytes must match exactly, including all identity fields.
    fn publish_bytes(
        parent: &Dir,
        name: &str,
        bytes: &[u8],
    ) -> std::result::Result<(), IssueFileError> {
        if Self::check_existing(parent, name, bytes)? {
            return sync_dir(parent);
        }
        let mut temporary = None;
        for _ in 0..16 {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let nonce = std::collections::hash_map::RandomState::new().hash_one(sequence);
            let name = format!(".adm-issue-tmp-{nonce:016x}-{sequence}");
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No)
                .nonblock(true);
            #[cfg(unix)]
            {
                use cap_fs_ext::OpenOptionsExt;
                options.mode(0o600);
            }
            match parent.open_with(&name, &options) {
                Ok(file) => {
                    temporary = Some((name, file));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(IssueFileError::Publication),
            }
        }
        let (temporary, mut file) = temporary.ok_or(IssueFileError::Publication)?;
        let outcome = (|| {
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| IssueFileError::Publication)?;
            match parent.hard_link(&temporary, parent, name) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(IssueFileError::Publication),
            }
            if !Self::check_existing(parent, name, bytes)? {
                return Err(IssueFileError::Publication);
            }
            sync_dir(parent)
        })();
        // Delete only this exclusively created temporary name. Orphans from a crash
        // are not authority; never erase somebody else's reservation or destination.
        let _ = parent.remove_file(&temporary);
        outcome
    }
    pub(super) fn publish_relative(
        root: &Dir,
        artifact: IssueArtifact,
    ) -> std::result::Result<String, IssueFileError> {
        if artifact.bytes.len() > MAX_ISSUE_ARTIFACT_BYTES {
            return Err(IssueFileError::Limit);
        }
        let (parent, name) = Self::output_parent(root, &artifact.path)?;
        // Detect a foreign destination before creating a reservation for it.
        Self::check_existing(&parent, &name, &artifact.bytes)?;
        Self::publish_bytes(&parent, &artifact.reservation_name(), &artifact.reservation)?;
        Self::publish_bytes(&parent, &name, &artifact.bytes)?;
        Ok(artifact.digest)
    }
}
