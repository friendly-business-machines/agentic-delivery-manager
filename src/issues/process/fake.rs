//! Scripted scope broker. No native program is ever launched or installed.
use super::*;
use std::collections::{BTreeSet, VecDeque};
pub enum PipeEvent {
    Bytes(Vec<u8>),
    Delay(Duration),
    Error(ProcessError),
    Pending,
}
pub struct Script {
    pub stdout: Vec<PipeEvent>,
    pub stderr: Vec<PipeEvent>,
    pub exit: i32,
    pub exit_delay: Duration,
    pub descendants_alive: bool,
    pub launch_error: Option<ProcessError>,
    pub launch_pending: bool,
}
impl Script {
    pub fn output(stdout: impl AsRef<str>) -> Self {
        Self {
            stdout: vec![PipeEvent::Bytes(stdout.as_ref().as_bytes().to_vec())],
            stderr: vec![],
            exit: 0,
            exit_delay: Duration::ZERO,
            descendants_alive: false,
            launch_error: None,
            launch_pending: false,
        }
    }
}
#[derive(Clone)]
pub struct RecordedLaunch {
    pub id: NativeCallId,
    pub program: String,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub stdin_closed: bool,
    pub inherit_environment: bool,
    pub directory: Arc<Dir>,
}
pub struct FakeProcessScope {
    containment: Containment,
    stop_on_cancel: bool,
    state: Arc<Mutex<State>>,
}
#[derive(Default)]
struct State {
    scripts: VecDeque<Script>,
    calls: Vec<RecordedLaunch>,
    jobs: BTreeMap<NativeCallId, ScopeState>,
    cancelled: BTreeSet<NativeCallId>,
}
impl FakeProcessScope {
    pub fn new(containment: Containment, stop_on_cancel: bool) -> Self {
        Self {
            containment,
            stop_on_cancel,
            state: Arc::new(Mutex::new(State::default())),
        }
    }
    pub fn push(&self, script: Script) {
        self.state
            .lock()
            .expect("fake scope mutex")
            .scripts
            .push_back(script)
    }
    pub fn calls(&self) -> Vec<RecordedLaunch> {
        self.state.lock().expect("fake scope mutex").calls.clone()
    }
    pub fn cancelled(&self, id: &NativeCallId) -> bool {
        self.state
            .lock()
            .expect("fake scope mutex")
            .cancelled
            .contains(id)
    }
    pub fn stopped(&self, id: &NativeCallId) {
        self.state
            .lock()
            .expect("fake scope mutex")
            .jobs
            .insert(id.clone(), ScopeState::Stopped);
    }
}
impl ProcessScope for FakeProcessScope {
    fn containment(&self) -> Containment {
        self.containment
    }
    fn launch(&self, launch: NativeLaunch) -> ProcessFuture<'_, ScopedProcess> {
        Box::pin(async move {
            let id = launch.id().clone();
            let script = {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| ProcessError::not_started(ProcessErrorKind::ScopeUnavailable))?;
                if state.jobs.contains_key(&id) || state.cancelled.contains(&id) {
                    return Err(ProcessError::not_started(ProcessErrorKind::Cancelled));
                }
                state.jobs.insert(id.clone(), ScopeState::Unknown);
                state.calls.push(RecordedLaunch {
                    id: id.clone(),
                    program: launch.program().into(),
                    args: launch.arguments().to_vec(),
                    environment: launch.environment().clone(),
                    stdin_closed: launch.stdin_closed(),
                    inherit_environment: launch.inherit_environment(),
                    directory: Arc::new(
                        launch
                            .directory()
                            .try_clone()
                            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?,
                    ),
                });
                state
                    .scripts
                    .pop_front()
                    .ok_or(ProcessError::not_started(ProcessErrorKind::Launch))?
            };
            if let Some(error) = script.launch_error {
                if error.effect == ProcessEffect::NotStarted {
                    self.stopped(&id)
                }
                return Err(error);
            }
            if script.launch_pending {
                return std::future::pending().await;
            }
            let state = self.state.clone();
            let exit_id = id.clone();
            let exit = Box::pin(async move {
                if !script.exit_delay.is_zero() {
                    tokio::time::sleep(script.exit_delay).await;
                }
                if !script.descendants_alive {
                    state
                        .lock()
                        .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                        .jobs
                        .insert(exit_id, ScopeState::Stopped);
                }
                Ok(script.exit)
            });
            Ok(ScopedProcess {
                id,
                stdout: Box::new(Pipe(script.stdout.into())),
                stderr: Box::new(Pipe(script.stderr.into())),
                exit,
            })
        })
    }
    fn request_cancel(&self, id: &NativeCallId) {
        if let Ok(mut state) = self.state.lock() {
            state.cancelled.insert(id.clone());
            if self.stop_on_cancel {
                state.jobs.insert(id.clone(), ScopeState::Stopped);
            }
        }
    }
    fn inspect<'a>(&'a self, id: &'a NativeCallId) -> ProcessFuture<'a, ScopeState> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                .jobs
                .get(id)
                .copied()
                .unwrap_or(ScopeState::Unknown))
        })
    }
}
struct Pipe(VecDeque<PipeEvent>);
impl ProcessPipe for Pipe {
    fn next_chunk(&mut self) -> ProcessFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            loop {
                match self.0.pop_front() {
                    Some(PipeEvent::Bytes(bytes)) => return Ok(Some(bytes)),
                    Some(PipeEvent::Delay(duration)) => tokio::time::sleep(duration).await,
                    Some(PipeEvent::Error(error)) => return Err(error),
                    Some(PipeEvent::Pending) => return std::future::pending().await,
                    None => return Ok(None),
                }
            }
        })
    }
}
