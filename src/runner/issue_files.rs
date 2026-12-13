//! Explicit capability-scoped workspace files; no ambient project discovery.
mod publication;
use super::records::Result;
use crate::issues::validate_issue_path;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::{Dir, OpenOptions};
pub use publication::{IssueArtifact, MAX_ISSUE_ARTIFACT_BYTES};
use std::{fmt, future::Future, io::Read, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

pub const MAX_ISSUE_REQUEST_BYTES: usize = 1024 * 1024;
#[derive(Debug, Clone)]
pub struct IssuePreparationLimits {
    pub request_bytes: usize,
    pub deadline: Duration,
}
impl Default for IssuePreparationLimits {
    fn default() -> Self {
        Self {
            request_bytes: MAX_ISSUE_REQUEST_BYTES,
            deadline: Duration::from_secs(30),
        }
    }
}
impl IssuePreparationLimits {
    pub fn validate(&self) -> Result<()> {
        if self.request_bytes == 0
            || self.request_bytes > MAX_ISSUE_REQUEST_BYTES
            || self.deadline.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.deadline)
                .is_none()
        {
            return Err("issue preparation limits must be positive, timer-representable, and within the 1 MiB request ceiling".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueFileError {
    UnsafePath,
    Unavailable,
    NotRegular,
    Limit,
    Deadline,
    NotConfigured,
    Collision,
    Publication,
}
impl fmt::Display for IssueFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnsafePath => "unsafe workspace input path",
            Self::Unavailable => "workspace input is missing or unreadable",
            Self::NotRegular => "workspace input must be a regular file",
            Self::Limit => "workspace input exceeds its byte bound",
            Self::Deadline => "workspace input deadline exceeded",
            Self::NotConfigured => "no workspace file port configured",
            Self::Collision => "issue artifact identity or content collision",
            Self::Publication => "issue artifact publication could not be confirmed",
        })
    }
}
impl std::error::Error for IssueFileError {}
pub type FileFuture<'a, T> =
    Pin<Box<dyn Future<Output = std::result::Result<T, IssueFileError>> + Send + 'a>>;
/// Embeddings must preserve byte bounds and containment. No returned raw I/O
/// diagnostic or request bytes are retained as an error by the runner.
pub trait IssueWorkspacePort: Send + Sync {
    fn read(&self, path: String, limit: usize) -> FileFuture<'_, Vec<u8>>;
    fn publish(&self, _artifact: IssueArtifact) -> FileFuture<'_, String> {
        Box::pin(async { Err(IssueFileError::NotConfigured) })
    }
}
/// Caller supplies an already selected directory capability. Each relative
/// component is opened without following symlinks. Detached OS reads retain a
/// worker permit: timeout/drop cannot create unlimited blocking filesystem jobs.
pub struct DirectoryWorkspace {
    root: Arc<Dir>,
    workers: Arc<Semaphore>,
}
impl DirectoryWorkspace {
    pub fn new(root: Dir, workers: usize) -> Result<Self> {
        if workers == 0 || workers > Semaphore::MAX_PERMITS {
            return Err("workspace worker capacity must be positive and representable".into());
        }
        Ok(Self {
            root: Arc::new(root),
            workers: Arc::new(Semaphore::new(workers)),
        })
    }
    fn read_relative(
        root: &Dir,
        path: &str,
        limit: usize,
    ) -> std::result::Result<Vec<u8>, IssueFileError> {
        validate_issue_path(path, false).map_err(|_| IssueFileError::UnsafePath)?;
        let mut parts: Vec<_> = path.split('/').filter(|part| *part != ".").collect();
        let name = parts.pop().ok_or(IssueFileError::UnsafePath)?;
        let mut parent = root.try_clone().map_err(|_| IssueFileError::Unavailable)?;
        for part in parts {
            parent = parent
                .open_dir_nofollow(part)
                .map_err(|_| IssueFileError::UnsafePath)?;
        }
        let before = parent
            .symlink_metadata(name)
            .map_err(|_| IssueFileError::Unavailable)?;
        if before.file_type().is_symlink() {
            return Err(IssueFileError::UnsafePath);
        }
        if !before.is_file() {
            return Err(IssueFileError::NotRegular);
        }
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No).nonblock(true);
        let file = parent
            .open_with(name, &options)
            .map_err(|_| IssueFileError::Unavailable)?;
        let metadata = file.metadata().map_err(|_| IssueFileError::Unavailable)?;
        if !metadata.is_file() {
            return Err(IssueFileError::NotRegular);
        }
        if metadata.len() > limit as u64 {
            return Err(IssueFileError::Limit);
        }
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| IssueFileError::Unavailable)?;
        if bytes.len() > limit {
            return Err(IssueFileError::Limit);
        }
        Ok(bytes)
    }
}
impl IssueWorkspacePort for DirectoryWorkspace {
    fn publish(&self, artifact: IssueArtifact) -> FileFuture<'_, String> {
        let root = self.root.clone();
        let workers = self.workers.clone();
        Box::pin(async move {
            let permit = workers
                .acquire_owned()
                .await
                .map_err(|_| IssueFileError::Unavailable)?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                Self::publish_relative(&root, artifact)
            })
            .await
            .map_err(|_| IssueFileError::Publication)?
        })
    }
    fn read(&self, path: String, limit: usize) -> FileFuture<'_, Vec<u8>> {
        let root = self.root.clone();
        let workers = self.workers.clone();
        Box::pin(async move {
            if limit == 0 || limit > MAX_ISSUE_REQUEST_BYTES {
                return Err(IssueFileError::Limit);
            }
            let permit = workers
                .acquire_owned()
                .await
                .map_err(|_| IssueFileError::Unavailable)?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                Self::read_relative(&root, &path, limit)
            })
            .await
            .map_err(|_| IssueFileError::Unavailable)?
        })
    }
}
