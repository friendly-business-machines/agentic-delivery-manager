//! Explicit scope for the Rust smoke host INSIDE one disposable Docker PID
//! namespace. No repository/socket mounts or Docker access from the child.
//! Remote cancellation is UNKNOWN, never inferred from closing a stream.
use agentic_delivery_manager::{
    adapters::{contracts::*, pi::profile::OAUTH_LOW_PROFILE, scope::*},
    runner::{ports::*, records::*},
};
use rustix::{
    fd::OwnedFd,
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::process::Command;
pub const IMAGE: &str = "sha256:fbebf2809fcdd29d80b978f65095dfc1d72220170f70feedab3d39d5fdfe50df";
struct Entry {
    scope: ScopeReference,
    launch: LaunchBinding,
    spawned: AtomicBool,
    closed: AtomicBool,
    stopped: AtomicBool,
    parent: Mutex<Option<Arc<OwnedFd>>>,
}
pub struct DockerScope {
    root: PathBuf,
    container: String,
    entries: Mutex<BTreeMap<String, Arc<Entry>>>,
}
impl DockerScope {
    pub fn new(root: PathBuf, container: String) -> Result<Self> {
        if container.len() != 64
            || !container.bytes().all(|c| c.is_ascii_hexdigit())
            || !std::path::Path::new("/.dockerenv").is_file()
            || std::fs::read_to_string("/proc/1/comm")
                .map_err(|_| "container guard unavailable")?
                .trim()
                != "timeout"
        {
            return Err("smoke host must run inside its explicit guarded Docker namespace".into());
        }
        Ok(Self {
            root,
            container,
            entries: Mutex::new(BTreeMap::new()),
        })
    }
    pub fn name() -> String {
        format!("docker-no-tools-{}", IMAGE.trim_start_matches("sha256:"))
    }
    fn entry(&self, scope: &ScopeReference) -> Result<Arc<Entry>> {
        self.entries
            .lock()
            .map_err(|_| "scope bindings unavailable")?
            .get(&scope.instance)
            .filter(|entry| entry.scope == *scope)
            .cloned()
            .ok_or_else(|| "unknown contained scope generation".into())
    }
    fn processes() -> Result<Vec<(u32, u32, String)>> {
        let mut rows = vec![];
        for item in std::fs::read_dir("/proc").map_err(|_| "process inventory unavailable")? {
            let path = item.map_err(|_| "process inventory unavailable")?.path();
            let Some(pid) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            if pid == 1 || pid == std::process::id() {
                continue;
            }
            let text = match std::fs::read_to_string(path.join("status")) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err("process inventory is incomplete".into()),
            };
            let parent = text
                .lines()
                .find_map(|line| {
                    line.strip_prefix("PPid:")
                        .and_then(|value| value.trim().parse().ok())
                })
                .ok_or("process identity unavailable")?;
            let name = text
                .lines()
                .find_map(|line| line.strip_prefix("Name:"))
                .ok_or("process name unavailable")?
                .trim()
                .to_owned();
            rows.push((pid, parent, name));
        }
        Ok(rows)
    }
    fn observation(entry: &Entry) -> Result<ScopeObservation> {
        let rows = Self::processes()?;
        let state = if !entry.spawned.load(Ordering::SeqCst) && entry.closed.load(Ordering::SeqCst)
        {
            ScopeState::NeverAdmitted
        } else if entry.stopped.load(Ordering::SeqCst) {
            ScopeState::Unknown(
                "local process stop confirmed separately; provider-side cancellation unproven"
                    .into(),
            )
        } else if local_idle_shape(&rows, std::process::id()) && {
            let parent = entry
                .parent
                .lock()
                .map_err(|_| "parent identity unavailable")?
                .clone();
            if let Some(parent) = parent {
                let mut fds = [rustix::event::PollFd::new(
                    &*parent,
                    rustix::event::PollFlags::IN,
                )];
                rustix::event::poll(
                    &mut fds,
                    Some(&rustix::event::Timespec {
                        tv_sec: 0,
                        tv_nsec: 0,
                    }),
                )
                .map_err(|_| "parent identity observation unavailable")?
                    == 0
            } else {
                false
            }
        } {
            ScopeState::Quiescent { continuable: true }
        } else {
            ScopeState::Active
        };
        Ok(ScopeObservation {
            scope: entry.scope.clone(),
            state,
        })
    }
    async fn kill_owned() -> Result<()> {
        for _ in 0..100 {
            let rows = Self::processes()?;
            if rows.is_empty() {
                return Ok(());
            }
            for (pid, _, _) in rows {
                if let Some(pid) = Pid::from_raw(pid as i32)
                    && let Ok(fd) = pidfd_open(pid, PidfdFlags::empty())
                {
                    let _ = pidfd_send_signal(&fd, Signal::KILL);
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Err("contained process cleanup unconfirmed".into())
    }
    pub async fn cleanup(&self) -> Result<()> {
        Self::kill_owned().await
    }
}
/// This attests ONLY local external-work inventory under the reviewed no-tools
/// profile. Native/model idleness still needs its independent correlated evidence.
pub fn local_idle_shape(rows: &[(u32, u32, String)], host: u32) -> bool {
    rows.len() == 1 && rows[0].0 != 0 && rows[0].0 != host && rows[0].1 == host && rows[0].2 == "pi"
}
impl ExecutionScope for DockerScope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            name: Self::name(),
            version: 1,
            hosts: ["linux".into()].into(),
            stable_identity: true,
            managed_descendants: true,
            independent_stop: true,
            admission_fence: true,
            quiescence_evidence: true,
        }
    }
    fn prepare(
        &self,
        binding: OperationBinding,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        Box::pin(async move {
            if launch.profile != OAUTH_LOW_PROFILE
                || !launch.tools.is_empty()
                || launch.directory.path != self.root.join("workspace")
            {
                return Err(
                    "contained smoke scope requires its explicit no-tools profile/workspace".into(),
                );
            }
            let mut entries = self
                .entries
                .lock()
                .map_err(|_| "scope bindings unavailable")?;
            if !entries.is_empty() {
                return Err("one original operation per smoke container".into());
            }
            let scope = ScopeReference {
                version: 1,
                instance: self.container.clone(),
                native_generation: self.container.clone(),
                operation: binding.key().clone(),
                request_digest: binding.request_digest().clone(),
            };
            entries.insert(
                scope.instance.clone(),
                Arc::new(Entry {
                    scope: scope.clone(),
                    launch,
                    spawned: AtomicBool::new(false),
                    closed: AtomicBool::new(false),
                    stopped: AtomicBool::new(false),
                    parent: Mutex::new(None),
                }),
            );
            Ok(scope)
        })
    }
    fn spawn(&self, scope: ScopeReference, spec: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async move {
            let entry = self.entry(&scope)?;
            if entry.closed.swap(true, Ordering::SeqCst)
                || entry.spawned.swap(true, Ordering::SeqCst)
            {
                return Err(SpawnFailure::NeverLaunched);
            }
            if spec.executable != entry.launch.executable.path
                || spec.argv0 != spec.executable.to_string_lossy()
                || spec.directory != entry.launch.directory.path
            {
                return Err(SpawnFailure::NeverLaunched);
            }
            let values = spec.environment.into_values();
            if values.contains_key(agentic_delivery_manager::adapters::pi::oauth::CARRIER) {
                return Err(SpawnFailure::NeverLaunched);
            }
            let mut command = Command::new(&spec.executable);
            command
                .arg0(spec.argv0)
                .args(spec.arguments)
                .current_dir(spec.directory)
                .env_clear()
                .envs(values)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            let child = command.spawn().map_err(|_| SpawnFailure::Uncertain)?;
            let pid = Pid::from_raw(child.id().ok_or(SpawnFailure::Uncertain)? as i32)
                .ok_or(SpawnFailure::Uncertain)?;
            let fd = pidfd_open(pid, PidfdFlags::empty()).map_err(|_| SpawnFailure::Uncertain)?;
            *entry.parent.lock().map_err(|_| SpawnFailure::Uncertain)? = Some(Arc::new(fd));
            Ok(ScopedChild { child, scope })
        })
    }
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        let entry = self.entry(&scope);
        Box::pin(async move { Self::observation(entry?.as_ref()) })
    }
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        let entry = self.entry(&scope);
        if let Ok(entry) = &entry {
            entry.closed.store(true, Ordering::SeqCst);
        }
        Box::pin(async move { Self::observation(entry?.as_ref()) })
    }
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        let entry = self.entry(&scope);
        if let Ok(entry) = &entry {
            entry.closed.store(true, Ordering::SeqCst);
            entry.stopped.store(true, Ordering::SeqCst);
        }
        Box::pin(async move {
            let entry = entry?;
            Self::kill_owned().await?;
            Self::observation(&entry)
        })
    }
}
