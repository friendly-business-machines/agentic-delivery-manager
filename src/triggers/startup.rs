//! Run-store publication is gated by durable activation acceptance, not issue history.
use super::catalog::{Activation, ActivationPhase, Catalog, RecoveryBlock, RecoveryStatus};
use crate::{run_store::RunStore, runner::records::Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupFault {
    AfterStage,
    AfterPublication,
}
#[derive(Clone, Default)]
pub struct StartupFailures(Arc<Mutex<Option<StartupFault>>>);
impl StartupFailures {
    pub fn fail_next(&self, fault: StartupFault) {
        *self.0.lock().unwrap() = Some(fault);
    }
    fn check(&self, fault: StartupFault) -> Result<()> {
        let mut pending = self
            .0
            .lock()
            .map_err(|_| "startup failure control poisoned")?;
        if *pending == Some(fault) {
            *pending = None;
            Err(format!("injected startup interruption {fault:?}"))
        } else {
            Ok(())
        }
    }
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Owner {
    activation: String,
    run: String,
    fingerprint: String,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn ensure_private(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.is_dir() {
                return Err("execution root/staging must be real directories".into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o077 != 0 {
                    return Err("execution root/staging must be private".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path).map_err(err)?;
            if let Some(parent) = path.parent() {
                File::open(parent).and_then(|f| f.sync_all()).map_err(err)?;
            }
        }
        Err(e) => return Err(err(e)),
    }
    Ok(())
}
fn sync_dir(path: &Path) -> Result<()> {
    File::open(path).and_then(|f| f.sync_all()).map_err(err)
}
fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}
#[cfg(target_os = "linux")]
fn publish(source: &Path, destination: &Path) -> Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        source,
        rustix::fs::CWD,
        destination,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(err)
}
#[cfg(not(target_os = "linux"))]
fn publish(_: &Path, _: &Path) -> Result<()> {
    Err("atomic no-replace run publication is not supported on this host".into())
}
/// Independently sampled, read-only execution evidence. Never initialize or
/// repair missing state, acquire a writer lease, or echo untrusted storage errors.
pub(crate) fn inspect_recovery(runs: &Path, accepted: &Activation) -> RecoveryStatus {
    let directory = runs.join(digest(accepted.header.run.as_str()));
    match fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if accepted.phase == ActivationPhase::Pending {
                RecoveryStatus::Unpublished
            } else {
                RecoveryStatus::Blocked(RecoveryBlock::MissingRunStore)
            };
        }
        Err(_) => return RecoveryStatus::Blocked(RecoveryBlock::UnreadableRunStore),
        Ok(_) => (),
    }
    let read = || -> Result<crate::run_store::RunView> {
        let directory = crate::run_store::checked_directory(runs, &accepted.header.run)?;
        let mut db = crate::run_store::connection(&directory.join("run.sqlite3"), false)?;
        let tx = db.transaction().map_err(err)?;
        let view = crate::run_store::load(&tx, &accepted.header.run)?;
        tx.commit().map_err(err)?;
        Ok(view)
    };
    let Ok(view) = read() else {
        return RecoveryStatus::Blocked(RecoveryBlock::UnreadableRunStore);
    };
    if view.header != accepted.header {
        return RecoveryStatus::Blocked(RecoveryBlock::FrozenInputMismatch);
    }
    if accepted.phase == ActivationPhase::Pending
        && (view.state.revision != 0 || view.state.epoch != 1)
    {
        return RecoveryStatus::Blocked(RecoveryBlock::UnexpectedPendingProgress);
    }
    if accepted.phase == ActivationPhase::Finished
        && !matches!(
            view.state.phase,
            crate::runner::records::Phase::Completed { .. }
        )
    {
        return RecoveryStatus::Blocked(RecoveryBlock::MissingTerminalEvidence);
    }
    if matches!(
        view.state.phase,
        crate::runner::records::Phase::ReconciliationRequired
    ) || !view.state.uncertain.is_empty()
    {
        return RecoveryStatus::Blocked(RecoveryBlock::ReconciliationRequired);
    }
    RecoveryStatus::Published {
        checkpoint_uncertainty: view.checkpoint_uncertainty(),
        administrative_hold: view.state.administrative_hold,
        phase: view.state.phase,
    }
}
struct Stage {
    root: PathBuf,
    directory: PathBuf,
    final_directory: PathBuf,
    _lock: File,
}
impl Catalog {
    /// Reuse the accepted activation and frozen input through every startup boundary.
    /// The returned writer is never a replacement execution for the same activation.
    pub async fn prepare_run(
        &self,
        id: &str,
        runs: &Path,
        faults: &StartupFailures,
    ) -> Result<RunStore> {
        let mut accepted = self.get(id.into()).await?;
        if accepted.phase == ActivationPhase::Finished {
            return Err(
                "accepted execution is already finished; recover/inspect it rather than restart it"
                    .into(),
            );
        }
        let root = runs.to_owned();
        let value = accepted.clone();
        let stage = tokio::task::spawn_blocking(move || stage(&root, &value))
            .await
            .map_err(err)??;
        if !exists(&stage.final_directory)? {
            if accepted.phase != ActivationPhase::Pending {
                return Err(
                    "ready activation's run store is missing; replacement dispatch refused".into(),
                );
            }
            // The lease and matching owner marker attribute this unpublished state.
            // No operation can have dispatched while the catalog remains pending.
            if exists(&stage.directory)? {
                let directory = stage.directory.clone();
                tokio::task::spawn_blocking(move || {
                    if !fs::symlink_metadata(&directory).map_err(err)?.is_dir() {
                        return Err("staged run is not a real directory".into());
                    }
                    fs::remove_dir_all(directory).map_err(err)
                })
                .await
                .map_err(err)??;
            }
            let store = RunStore::create(&stage.root, accepted.header.clone()).await?;
            store.close().await?;
            faults.check(StartupFault::AfterStage)?;
            let source = stage.directory.clone();
            let destination = stage.final_directory.clone();
            let parent = runs.to_owned();
            let staging_root = stage.root.clone();
            tokio::task::spawn_blocking(move || {
                crate::run_store::regular(&source.join("run.sqlite3"))?;
                File::open(source.join("run.sqlite3"))
                    .and_then(|f| f.sync_all())
                    .map_err(err)?;
                sync_dir(&source)?;
                publish(&source, &destination)?;
                sync_dir(&parent)?;
                sync_dir(&staging_root)
            })
            .await
            .map_err(err)??;
            faults.check(StartupFault::AfterPublication)?;
        }
        let view = RunStore::inspect(runs, &accepted.header.run).await?;
        if view.header != accepted.header {
            return Err("published run does not match accepted activation".into());
        }
        if accepted.phase == ActivationPhase::Pending {
            if view.state.revision != 0 || view.state.epoch != 1 {
                return Err("pending activation contains unexpected execution progress".into());
            }
            accepted = self
                .phase(
                    accepted.id,
                    ActivationPhase::Pending,
                    ActivationPhase::Ready,
                )
                .await?;
        }
        drop(stage);
        let (project, environment) = self.identities();
        RunStore::open(runs, &accepted.header.run, project, environment).await
    }
    pub(crate) async fn running(&self, accepted: &Activation) -> Result<()> {
        let current = self.get(accepted.id.clone()).await?;
        if current.phase == ActivationPhase::Ready {
            self.phase(current.id, ActivationPhase::Ready, ActivationPhase::Running)
                .await?;
        } else if current.phase != ActivationPhase::Running {
            return Err("activation is not ready for runner startup".into());
        }
        Ok(())
    }
    pub async fn record_finished(&self, id: &str, runs: &Path) -> Result<()> {
        let current = self.get(id.into()).await?;
        let view = RunStore::inspect(runs, &current.header.run).await?;
        if view.header != current.header
            || !matches!(
                view.state.phase,
                crate::runner::records::Phase::Completed { .. }
            )
        {
            return Err(
                "cannot release activation capacity without its terminal run evidence".into(),
            );
        }
        if current.phase != ActivationPhase::Finished {
            self.phase(current.id, current.phase, ActivationPhase::Finished)
                .await?;
        }
        Ok(())
    }
}
fn stage(runs: &Path, accepted: &Activation) -> Result<Stage> {
    ensure_private(runs)?;
    let staging = runs.join(".trigger-staging");
    ensure_private(&staging)?;
    let root = staging.join(digest(&accepted.id));
    ensure_private(&root)?;
    let lock_path = root.join("publication.lock");
    let lock = match crate::run_store::new_private_file(&lock_path) {
        Ok(file) => file,
        Err(_) => {
            crate::run_store::regular(&lock_path)?;
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(lock_path)
                .map_err(err)?
        }
    };
    lock.try_lock()
        .map_err(|_| "activation publication already has a local writer")?;
    let expected = Owner {
        activation: accepted.id.clone(),
        run: accepted.header.run.to_string(),
        fingerprint: accepted.header.fingerprint.clone(),
    };
    let owner_path = root.join("owner.json");
    if exists(&owner_path)? {
        crate::run_store::regular(&owner_path)?;
        let owner: Owner = crate::run_store::decode(&fs::read(owner_path).map_err(err)?)?;
        if owner != expected {
            return Err("staging ownership does not match activation".into());
        }
    } else {
        // A partial directory without an owner is not sufficient proof for deletion.
        if fs::read_dir(&root).map_err(err)?.count() != 1 {
            return Err("unattributed staging content requires inspection".into());
        }
        let mut file = crate::run_store::new_private_file(&owner_path)?;
        file.write_all(&crate::run_store::encode(&expected)?)
            .map_err(err)?;
        file.sync_all().map_err(err)?;
        sync_dir(&root)?;
    }
    let name = digest(accepted.header.run.as_str());
    Ok(Stage {
        directory: root.join(&name),
        final_directory: runs.join(name),
        root,
        _lock: lock,
    })
}
