//! Read-only native preflight files, relative to the exact configured cwd.
use super::*;
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::OpenOptions;
use std::io::Read;
impl NativeProcessPort {
    pub fn require_containment(&self) -> ProcessResult<()> {
        if self
            .scope
            .as_ref()
            .is_none_or(|s| s.containment() != Containment::TrackedDescendants)
        {
            Err(ProcessError::not_started(ProcessErrorKind::ScopeRequired))
        } else {
            Ok(())
        }
    }
    async fn project_read<T: Send + 'static>(
        &self,
        read: impl FnOnce(Dir) -> ProcessResult<T> + Send + 'static,
    ) -> ProcessResult<T> {
        let root = self.root.clone();
        let relative = self.relative_root.clone();
        let capacity = self.capacity.clone();
        tokio::time::timeout(self.limits.deadline, async move {
            let permit = capacity
                .acquire_owned()
                .await
                .map_err(|_| ProcessError::not_started(ProcessErrorKind::ScopeUnavailable))?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let mut cwd = root.try_clone().map_err(input)?;
                for part in relative.split('/').filter(|p| !p.is_empty() && *p != ".") {
                    cwd = cwd.open_dir_nofollow(part).map_err(input)?;
                }
                read(cwd)
            })
            .await
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?
        })
        .await
        .unwrap_or_else(|_| Err(ProcessError::not_started(ProcessErrorKind::Deadline)))
    }
    /// Missing optional files are distinct from symlinks/unreadable paths. The
    /// configured cwd itself must already exist; there is no ancestor discovery.
    pub async fn read_project_file(
        &self,
        path: &str,
        limit: usize,
    ) -> ProcessResult<Option<Vec<u8>>> {
        super::super::validate_issue_path(path, false)
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?;
        if limit == 0 || limit > 1024 * 1024 {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        let path = path.to_owned();
        self.project_read(move |mut cwd| {
            let mut parts: Vec<_> = path.split('/').filter(|p| *p != ".").collect();
            let name = parts
                .pop()
                .ok_or(ProcessError::not_started(ProcessErrorKind::Input))?;
            for part in parts {
                match cwd.open_dir_nofollow(part) {
                    Ok(dir) => cwd = dir,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(e) => return Err(input(e)),
                }
            }
            let metadata = match cwd.symlink_metadata(name) {
                Ok(value) => value,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(input(e)),
            };
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(ProcessError::not_started(ProcessErrorKind::Input));
            }
            let mut options = OpenOptions::new();
            options.read(true).follow(FollowSymlinks::No).nonblock(true);
            let file = cwd.open_with(name, &options).map_err(input)?;
            let metadata = file.metadata().map_err(input)?;
            if !metadata.is_file() {
                return Err(ProcessError::not_started(ProcessErrorKind::Input));
            }
            if metadata.len() > limit as u64 {
                return Err(ProcessError::not_started(ProcessErrorKind::OutputLimit));
            }
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(input)?;
            if bytes.len() > limit {
                return Err(ProcessError::not_started(ProcessErrorKind::OutputLimit));
            }
            Ok(Some(bytes))
        })
        .await
    }
    pub async fn project_directory_exists(&self, path: &str) -> ProcessResult<bool> {
        super::super::validate_issue_path(path, false)
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?;
        let path = path.to_owned();
        self.project_read(move |mut cwd| {
            for part in path.split('/').filter(|p| *p != ".") {
                match cwd.open_dir_nofollow(part) {
                    Ok(dir) => cwd = dir,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                    Err(e) => return Err(input(e)),
                }
            }
            Ok(true)
        })
        .await
    }
    pub async fn cancel_read(&self, epoch: &str, read: &str) -> ProcessResult<()> {
        let ids: Vec<_> = self.active.lock()
            .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
            .keys().filter(|id| matches!(id, NativeCallId::Discovery { epoch: e, read: r, .. } if e == epoch && r == read))
            .cloned().collect();
        if let Some(scope) = &self.scope {
            for id in &ids {
                scope.request_cancel(id);
            }
        }
        let mut unresolved = false;
        for id in ids {
            if self.cancel(&id).await? != ScopeState::Stopped {
                unresolved = true;
            }
        }
        if unresolved {
            return Err(ProcessError::possible(ProcessErrorKind::ScopeUnknown));
        }
        Ok(())
    }
    pub async fn cancel_operation(
        &self,
        run: &str,
        visit: &str,
        operation: &str,
    ) -> ProcessResult<()> {
        let ids: Vec<_> = self
            .active
            .lock()
            .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
            .keys()
            .filter(|id| matches!(id, NativeCallId::Workflow { run: r, visit: v, operation: op, .. } if r == run && v == visit && op == operation))
            .cloned()
            .collect();
        if let Some(scope) = &self.scope {
            for id in &ids {
                scope.request_cancel(id);
            }
        }
        for id in ids {
            let _ = self.cancel(&id).await;
        }
        Ok(())
    }
}
fn input(_: std::io::Error) -> ProcessError {
    ProcessError::not_started(ProcessErrorKind::Input)
}
