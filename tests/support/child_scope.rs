//! Linux TEST scope for approved non-forking fixtures only, NOT a production scope.
//! pidfds bind the original child across PID reuse. The Pi fixture permits one
//! business input, no tools/subprocesses/network, and writes a settlement marker.
use agentic_delivery_manager::{
    adapters::{contracts::*, scope::*},
    runner::{ports::PortFuture, records::*},
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
};
use std::{
    collections::BTreeMap,
    os::fd::OwnedFd,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
struct Owned {
    reference: ScopeReference,
    launch: LaunchBinding,
    closed: bool,
    admitting: bool,
    admitted: bool,
    pidfd: Option<Arc<OwnedFd>>,
    pid: u32,
}
pub struct ChildScope {
    pub root: PathBuf,
    sequence: AtomicU64,
    owned: Mutex<BTreeMap<String, Owned>>,
    pub uncertain: AtomicBool,
    pub launches: Mutex<Vec<ScopeReference>>,
    pub attempts: AtomicU64,
    pub preparations: AtomicU64,
    pub stops: AtomicU64,
    pub max_live: AtomicU64,
    pub prepare_gate: tokio::sync::watch::Sender<bool>,
    pub mode: Mutex<String>,
    pub oauth_low: AtomicBool,
}
impl ChildScope {
    pub fn new(root: PathBuf) -> Self {
        std::fs::create_dir_all(&root).unwrap();
        Self {
            root,
            sequence: AtomicU64::new(0),
            owned: Mutex::new(BTreeMap::new()),
            uncertain: AtomicBool::new(false),
            launches: Mutex::new(vec![]),
            attempts: AtomicU64::new(0),
            preparations: AtomicU64::new(0),
            stops: AtomicU64::new(0),
            max_live: AtomicU64::new(0),
            prepare_gate: tokio::sync::watch::channel(true).0,
            mode: Mutex::new("driver-auto".into()),
            oauth_low: AtomicBool::new(false),
        }
    }
    pub fn live_children(&self) -> usize {
        self.owned
            .lock()
            .unwrap()
            .values()
            .filter(|entry| {
                entry
                    .pidfd
                    .as_ref()
                    .is_some_and(|fd| !Self::exited(fd).unwrap())
            })
            .count()
    }
    fn lookup<'a>(
        owned: &'a mut BTreeMap<String, Owned>,
        scope: &ScopeReference,
    ) -> Result<&'a mut Owned> {
        owned
            .get_mut(&scope.instance)
            .filter(|entry| entry.reference == *scope)
            .ok_or("unknown fixture scope generation".into())
    }
    fn exited(fd: &OwnedFd) -> Result<bool> {
        let mut polls = [PollFd::new(fd, PollFlags::IN)];
        poll(
            &mut polls,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        )
        .map(|n| n != 0)
        .map_err(|_| "fixture pidfd observation failed".into())
    }
    fn observation(&self, scope: ScopeReference) -> Result<ScopeObservation> {
        let mut owned = self.owned.lock().unwrap();
        let entry = Self::lookup(&mut owned, &scope)?;
        let state = if self.uncertain.load(Ordering::SeqCst) {
            ScopeState::Unknown("fixture deliberately withholds scope proof".into())
        } else if entry.admitting {
            ScopeState::Unknown("fixture launch admission unresolved".into())
        } else if !entry.admitted && entry.closed {
            ScopeState::NeverAdmitted
        } else if entry
            .pidfd
            .as_ref()
            .is_some_and(|fd| Self::exited(fd).unwrap_or(false))
            || (entry.launch.adapter == "pi"
                && entry.closed
                && std::fs::read(self.root.join(entry.pid.to_string()))
                    .ok()
                    .as_deref()
                    == Some(b"settled"))
        {
            ScopeState::Quiescent {
                continuable: entry.launch.adapter == "pi",
            }
        } else {
            ScopeState::Active
        };
        Ok(ScopeObservation { scope, state })
    }
}
impl ExecutionScope for ChildScope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            version: 1,
            name: "fixture-pidfd-no-forks".into(),
            hosts: ["linux".into()].into(),
            stable_identity: true,
            admission_fence: true,
            managed_descendants: true,
            quiescence_evidence: true,
            independent_stop: true,
        }
    }
    fn prepare(
        &self,
        binding: OperationBinding,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        Box::pin(async move {
            self.preparations.fetch_add(1, Ordering::SeqCst);
            let mut gate = self.prepare_gate.subscribe();
            let _ = gate
                .wait_for(|open| *open)
                .await
                .map_err(|_| "fixture prepare gate closed")?;
            if !launch.tools.is_empty() {
                return Err("fixture scope supports no process-capable tools".into());
            }
            let sequence = self.sequence.fetch_add(1, Ordering::SeqCst);
            let token = format!("{}-{sequence}", self.root.display());
            let reference = ScopeReference {
                version: 1,
                instance: token.clone(),
                native_generation: token.clone(),
                operation: binding.key().clone(),
                request_digest: binding.request_digest().clone(),
            };
            let mut owned = self.owned.lock().unwrap();
            if owned.len() >= 1024 {
                return Err("fixture scope retention exhausted".into());
            }
            owned.insert(
                token,
                Owned {
                    reference: reference.clone(),
                    launch,
                    closed: false,
                    admitting: false,
                    admitted: false,
                    pidfd: None,
                    pid: 0,
                },
            );
            Ok(reference)
        })
    }
    fn spawn(&self, scope: ScopeReference, spec: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async move {
            {
                let mut owned = self.owned.lock().unwrap();
                let entry = Self::lookup(&mut owned, &scope)?;
                if entry.closed
                    || entry.admitted
                    || entry.admitting
                    || spec.executable != entry.launch.executable.path
                    || spec.directory != entry.launch.directory.path
                {
                    return Err(
                        "fixture admission closed or immutable executable/cwd changed".into(),
                    );
                }
                entry.admitting = true;
            }
            let mut command = tokio::process::Command::new(spec.executable);
            {
                use std::os::unix::process::CommandExt;
                command.as_std_mut().arg0(spec.argv0);
            }
            command
                .args(spec.arguments)
                .current_dir(spec.directory)
                .env_clear()
                .envs({
                    let values = spec.environment.into_values();
                    assert!(
                        !values
                            .contains_key(agentic_delivery_manager::adapters::pi::oauth::CARRIER),
                        "OAuth carrier leaked into child environment"
                    );
                    values
                })
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let launched = {
                let mut owned = self.owned.lock().unwrap();
                let entry = Self::lookup(&mut owned, &scope)?;
                if entry.closed {
                    entry.admitting = false;
                    return Err("fixture launch fenced by stop".into());
                }
                self.attempts.fetch_add(1, Ordering::SeqCst);
                let child = match command.spawn() {
                    Ok(child) => child,
                    Err(_) => {
                        entry.admitting = false;
                        entry.closed = true;
                        return Err(SpawnFailure::NeverLaunched);
                    }
                };
                let pid = child.id().unwrap();
                entry.admitted = true;
                entry.closed = true;
                let fd = pidfd_open(Pid::from_raw(pid as i32).unwrap(), PidfdFlags::empty());
                if let Ok(fd) = fd {
                    entry.admitting = false;
                    entry.pidfd = Some(Arc::new(fd));
                    entry.pid = pid;
                    Ok((child, pid))
                } else {
                    Err(child)
                }
            };
            let (child, pid) = match launched {
                Ok(value) => value,
                Err(mut child) => {
                    let _ = child.kill().await;
                    return Err("fixture host has no stable pidfd proof".into());
                }
            };
            let _ = std::fs::remove_file(self.root.join(pid.to_string()));
            self.launches.lock().unwrap().push(scope.clone());
            self.max_live
                .fetch_max(self.live_children() as u64, Ordering::SeqCst);
            Ok(ScopedChild { scope, child })
        })
    }
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move {
            Self::lookup(&mut self.owned.lock().unwrap(), &scope)?.closed = true;
            self.observation(scope)
        })
    }
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move { self.observation(scope) })
    }
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let fd = {
                let mut owned = self.owned.lock().unwrap();
                let entry = Self::lookup(&mut owned, &scope)?;
                entry.closed = true;
                entry.pidfd.clone()
            };
            if let Some(fd) = fd {
                if !Self::exited(&fd)? {
                    let _ = pidfd_send_signal(&*fd, Signal::TERM);
                }
                let _ = tokio::time::timeout(Duration::from_secs(1), async {
                    while !Self::exited(&fd).unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                })
                .await;
            }
            self.observation(scope)
        })
    }
}
