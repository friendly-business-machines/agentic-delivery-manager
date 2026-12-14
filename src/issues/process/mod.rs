//! Bounded native-tool transport. Launch requires an embedding-owned tracked
//! descendant scope; there is no PID-only, shell, or uncontained fallback.
pub mod fake;
mod files;
use super::TrackerConnection;
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use std::{
    collections::BTreeMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum NativeCallId {
    Workflow {
        run: String,
        visit: String,
        operation: String,
        sequence: u16,
    },
    Discovery {
        epoch: String,
        read: String,
        sequence: u16,
    },
}
impl NativeCallId {
    pub fn with_sequence(&self, sequence: u16) -> Self {
        match self {
            Self::Workflow {
                run,
                visit,
                operation,
                ..
            } => Self::Workflow {
                run: run.clone(),
                visit: visit.clone(),
                operation: operation.clone(),
                sequence,
            },
            Self::Discovery { epoch, read, .. } => Self::Discovery {
                epoch: epoch.clone(),
                read: read.clone(),
                sequence,
            },
        }
    }
    fn validate(&self) -> ProcessResult<()> {
        let parts: Vec<&str> = match self {
            Self::Workflow {
                run,
                visit,
                operation,
                ..
            } => vec![run, visit, operation],
            Self::Discovery { epoch, read, .. } => vec![epoch, read],
        };
        if parts
            .iter()
            .any(|s| s.is_empty() || s.len() > 256 || s.contains('\0'))
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessEffect {
    NotStarted,
    MayHaveStarted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeState {
    Stopped,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Containment {
    Unavailable,
    TrackedDescendants,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessErrorKind {
    Input,
    ScopeRequired,
    ScopeUnavailable,
    ExecutableMissing,
    Permission,
    UnsupportedVersion,
    Launch,
    OutputLimit,
    Deadline,
    Cancelled,
    ScopeUnknown,
    Protocol,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessError {
    pub kind: ProcessErrorKind,
    pub effect: ProcessEffect,
    pub quiescence: ScopeState,
}
impl ProcessError {
    pub fn not_started(kind: ProcessErrorKind) -> Self {
        Self {
            kind,
            effect: ProcessEffect::NotStarted,
            quiescence: ScopeState::Stopped,
        }
    }
    pub fn possible(kind: ProcessErrorKind) -> Self {
        Self {
            kind,
            effect: ProcessEffect::MayHaveStarted,
            quiescence: ScopeState::Unknown,
        }
    }
}
impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "native tool {:?} ({:?}, {:?})",
            self.kind, self.effect, self.quiescence
        )
    }
}
impl std::error::Error for ProcessError {}
pub type ProcessResult<T> = Result<T, ProcessError>;
pub type ProcessFuture<'a, T> = Pin<Box<dyn Future<Output = ProcessResult<T>> + Send + 'a>>;
#[derive(Debug, Clone)]
pub struct ProcessLimits {
    pub deadline: Duration,
    pub cancellation_grace: Duration,
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
    pub argument_bytes: usize,
    pub max_arguments: usize,
    pub workers: usize,
}
impl Default for ProcessLimits {
    fn default() -> Self {
        Self {
            deadline: Duration::from_secs(30),
            cancellation_grace: Duration::from_secs(5),
            stdout_bytes: 8 * 1024 * 1024,
            stderr_bytes: 64 * 1024,
            argument_bytes: 1024 * 1024,
            max_arguments: 256,
            workers: 4,
        }
    }
}
impl ProcessLimits {
    pub fn validate(&self) -> ProcessResult<()> {
        if self.deadline.is_zero()
            || self.cancellation_grace.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.deadline)
                .is_none()
            || tokio::time::Instant::now()
                .checked_add(self.cancellation_grace)
                .is_none()
            || [
                self.stdout_bytes,
                self.stderr_bytes,
                self.argument_bytes,
                self.max_arguments,
                self.workers,
            ]
            .contains(&0)
            || self.workers > Semaphore::MAX_PERMITS
            || [self.stdout_bytes, self.stderr_bytes, self.argument_bytes]
                .iter()
                .any(|n| *n > isize::MAX as usize)
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        Ok(())
    }
}
/// Provider codecs choose protocol atoms; user text belongs in option_value or
/// positional, never in a shell string. Scope implementations pass these exact
/// argv elements to the selected executable, with no shell or word splitting.
#[derive(Clone, Copy, Default)]
enum NativeProtocol {
    #[default]
    Generic,
    BeadsV1,
}
#[derive(Clone, Default)]
pub struct NativeArgs(Vec<String>, NativeProtocol);
impl NativeArgs {
    pub fn new() -> Self {
        Self::default()
    }
    /// Fixed pinned protocol and explicit cwd-local store selection. No arbitrary
    /// tracker/control environment is supplied by workflow data or this builder.
    pub fn beads_v1() -> Self {
        Self(Vec::new(), NativeProtocol::BeadsV1)
    }
    pub fn word(mut self, value: &str) -> ProcessResult<Self> {
        if self.0.iter().any(|a| a == "--")
            || value.is_empty()
            || value.starts_with('-')
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        self.0.push(value.into());
        Ok(self)
    }
    pub fn flag(mut self, flag: &str) -> ProcessResult<Self> {
        check_flag(flag)?;
        let end = self
            .0
            .iter()
            .position(|a| a == "--")
            .unwrap_or(self.0.len());
        self.0.insert(end, flag.into());
        Ok(self)
    }
    pub fn option_value(mut self, flag: &str, value: &str) -> ProcessResult<Self> {
        check_flag(flag)?;
        if value.contains('\0') {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        let end = self
            .0
            .iter()
            .position(|a| a == "--")
            .unwrap_or(self.0.len());
        self.0.insert(end, format!("{flag}={value}"));
        Ok(self)
    }
    pub fn positional(mut self, value: &str) -> ProcessResult<Self> {
        if self.0.iter().any(|a| a == "--")
            || value.is_empty()
            || value.starts_with('-')
            || value.chars().any(char::is_control)
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        self.0.push(value.into());
        Ok(self)
    }
    /// Append one terminal positional data value after the native end-of-options
    /// marker. Later flag/option builders insert BEFORE the marker; they can
    /// never become appended comment/title text. More positional words reject.
    pub fn end_value(mut self, value: &str) -> ProcessResult<Self> {
        if self.0.iter().any(|a| a == "--") || value.contains('\0') {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        self.0.push("--".into());
        self.0.push(value.into());
        Ok(self)
    }
    pub fn values(&self) -> &[String] {
        &self.0
    }
}
fn check_flag(flag: &str) -> ProcessResult<()> {
    if !flag.starts_with("--")
        || flag.len() < 3
        || !flag[2..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(ProcessError::not_started(ProcessErrorKind::Input));
    }
    Ok(())
}
/// Closed environment, not a snapshot of the host environment. Provider-side
/// administrative settings/hooks must still be checked by the pinned adapter.
#[derive(Clone, Default)]
pub struct NativeEnvironment(BTreeMap<String, String>);
impl NativeEnvironment {
    pub fn new(values: BTreeMap<String, String>) -> ProcessResult<Self> {
        const ALLOWED: &[&str] = &[
            "PATH",
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "TMPDIR",
            "TMP",
            "TEMP",
            "LANG",
            "LC_ALL",
            "TZ",
        ];
        if values
            .iter()
            .any(|(k, v)| !ALLOWED.contains(&k.as_str()) || v.contains('\0'))
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        Ok(Self(values))
    }
    fn closed(&self) -> BTreeMap<String, String> {
        let mut env = self.0.clone();
        env.insert("LC_ALL".into(), "C.UTF-8".into());
        env.insert("NO_COLOR".into(), "1".into());
        env.insert("TERM".into(), "dumb".into());
        env
    }
}
/// Sealed launch description. The scope must clear inherited environment, close
/// stdin and establish cwd from the directory capability, not a racy path string.
pub struct NativeLaunch {
    id: NativeCallId,
    program: String,
    args: NativeArgs,
    cwd: Dir,
    environment: BTreeMap<String, String>,
}
impl NativeLaunch {
    pub fn id(&self) -> &NativeCallId {
        &self.id
    }
    pub fn program(&self) -> &str {
        &self.program
    }
    pub fn arguments(&self) -> &[String] {
        self.args.values()
    }
    pub fn directory(&self) -> &Dir {
        &self.cwd
    }
    pub fn environment(&self) -> &BTreeMap<String, String> {
        &self.environment
    }
    pub fn stdin_closed(&self) -> bool {
        true
    }
    pub fn inherit_environment(&self) -> bool {
        false
    }
}
pub trait ProcessPipe: Send {
    fn next_chunk(&mut self) -> ProcessFuture<'_, Option<Vec<u8>>>;
}
pub struct ScopedProcess {
    pub id: NativeCallId,
    pub stdout: Box<dyn ProcessPipe>,
    pub stderr: Box<dyn ProcessPipe>,
    pub exit: ProcessFuture<'static, i32>,
}
/// Explicit embedding trust boundary, not a portable OS sandbox implementation.
/// A scope owns jobs independently of observer futures. It must correlate IDs,
/// refuse duplicate launches, serialize cancel intent against late launch, and
/// attest ALL tracked descendants stopped (never just a reaped direct child PID).
pub trait ProcessScope: Send + Sync {
    fn containment(&self) -> Containment;
    fn launch(&self, launch: NativeLaunch) -> ProcessFuture<'_, ScopedProcess>;
    fn request_cancel(&self, id: &NativeCallId);
    fn inspect<'a>(&'a self, id: &'a NativeCallId) -> ProcessFuture<'a, ScopeState>;
}
/// Transient tool bytes, not a durable issue receipt. No Debug/Serialize dump.
pub struct NativeOutput {
    pub exit: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}
impl NativeOutput {
    pub fn stdout(&self) -> &[u8] {
        &self.stdout
    }
    pub fn stderr(&self) -> &[u8] {
        &self.stderr
    }
    pub fn require_version(&self, expected: &str) -> ProcessResult<()> {
        if self.exit != 0 || std::str::from_utf8(&self.stdout).ok().map(str::trim) != Some(expected)
        {
            return Err(ProcessError {
                kind: ProcessErrorKind::UnsupportedVersion,
                effect: ProcessEffect::MayHaveStarted,
                quiescence: ScopeState::Stopped,
            });
        }
        Ok(())
    }
}
struct Active {
    scope: Arc<dyn ProcessScope>,
    _permit: OwnedSemaphorePermit,
}
struct CancelGuard {
    scope: Arc<dyn ProcessScope>,
    id: NativeCallId,
    armed: bool,
}
impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            self.scope.request_cancel(&self.id);
        }
    }
}
pub struct NativeProcessPort {
    connection: TrackerConnection,
    root: Arc<Dir>,
    relative_root: String,
    program: String,
    environment: NativeEnvironment,
    scope: Option<Arc<dyn ProcessScope>>,
    limits: ProcessLimits,
    capacity: Arc<Semaphore>,
    active: Mutex<BTreeMap<NativeCallId, Active>>,
}
impl NativeProcessPort {
    pub fn new(
        connection: &TrackerConnection,
        root: Dir,
        environment: NativeEnvironment,
        scope: Option<Arc<dyn ProcessScope>>,
        limits: ProcessLimits,
    ) -> ProcessResult<Self> {
        connection
            .validate()
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?;
        limits.validate()?;
        let (relative_root, program) = match connection {
            TrackerConnection::BacklogMd { root, executable } => (
                root.clone(),
                executable.clone().unwrap_or_else(|| "backlog".into()),
            ),
            TrackerConnection::Beads { root, executable } => (
                root.clone(),
                executable.clone().unwrap_or_else(|| "bd".into()),
            ),
            _ => return Err(ProcessError::not_started(ProcessErrorKind::Input)),
        };
        Ok(Self {
            connection: connection.clone(),
            root: Arc::new(root),
            relative_root,
            program,
            environment,
            scope,
            capacity: Arc::new(Semaphore::new(limits.workers)),
            limits,
            active: Mutex::default(),
        })
    }
    pub fn connection(&self) -> &TrackerConnection {
        &self.connection
    }
    pub async fn cancel(&self, id: &NativeCallId) -> ProcessResult<ScopeState> {
        let scope = self
            .active
            .lock()
            .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
            .get(id)
            .map(|a| a.scope.clone());
        let Some(scope) = scope else {
            return Ok(ScopeState::Unknown);
        };
        scope.request_cancel(id);
        let state = tokio::time::timeout(self.limits.cancellation_grace, scope.inspect(id))
            .await
            .unwrap_or(Ok(ScopeState::Unknown))
            .unwrap_or(ScopeState::Unknown);
        if state == ScopeState::Stopped {
            self.active
                .lock()
                .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                .remove(id);
        }
        Ok(state)
    }
    pub async fn execute(&self, id: NativeCallId, args: NativeArgs) -> ProcessResult<NativeOutput> {
        id.validate()?;
        if matches!(args.1, NativeProtocol::BeadsV1)
            && self.connection.provider() != super::Provider::Beads
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        let mut environment = self.environment.closed();
        if matches!(args.1, NativeProtocol::BeadsV1) {
            environment.insert("BD_JSON_ENVELOPE".into(), "1".into());
            environment.insert("BEADS_DIR".into(), ".beads".into());
            environment.insert("BEADS_DOLT_SHARED_SERVER".into(), "0".into());
            environment.insert("BD_DOLT_SHARED_SERVER".into(), "false".into());
        }
        let scope = self
            .scope
            .as_ref()
            .ok_or(ProcessError::not_started(ProcessErrorKind::ScopeRequired))?
            .clone();
        if scope.containment() != Containment::TrackedDescendants {
            return Err(ProcessError::not_started(ProcessErrorKind::ScopeRequired));
        }
        if self
            .active
            .lock()
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::ScopeUnavailable))?
            .contains_key(&id)
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        let size = args.0.iter().try_fold(self.program.len(), |n, a| {
            n.checked_add(a.len())?.checked_add(1)
        });
        if args.0.len() > self.limits.max_arguments
            || size.is_none_or(|n| n > self.limits.argument_bytes)
        {
            return Err(ProcessError::not_started(ProcessErrorKind::Input));
        }
        // Queue/cwd preparation cannot start a tool. Detached filesystem work retains
        // its capacity permit and cannot invoke a late process launch.
        let prepare =
            async {
                let permit =
                    self.capacity.clone().acquire_owned().await.map_err(|_| {
                        ProcessError::not_started(ProcessErrorKind::ScopeUnavailable)
                    })?;
                let root = self.root.clone();
                let relative = self.relative_root.clone();
                tokio::task::spawn_blocking(move || {
                    let mut cwd = root
                        .try_clone()
                        .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?;
                    for part in relative.split('/').filter(|p| !p.is_empty() && *p != ".") {
                        cwd = cwd
                            .open_dir_nofollow(part)
                            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?;
                    }
                    Ok((cwd, permit))
                })
                .await
                .map_err(|_| ProcessError::not_started(ProcessErrorKind::Input))?
            };
        let deadline = tokio::time::Instant::now() + self.limits.deadline;
        let (cwd, permit) = tokio::time::timeout_at(deadline, prepare)
            .await
            .map_err(|_| ProcessError::not_started(ProcessErrorKind::Deadline))??;
        {
            let mut active = self
                .active
                .lock()
                .map_err(|_| ProcessError::not_started(ProcessErrorKind::ScopeUnavailable))?;
            if active.contains_key(&id) {
                return Err(ProcessError::not_started(ProcessErrorKind::Input));
            }
            active.insert(
                id.clone(),
                Active {
                    scope: scope.clone(),
                    _permit: permit,
                },
            );
        }
        let mut guard = CancelGuard {
            scope: scope.clone(),
            id: id.clone(),
            armed: true,
        };
        let work = async {
            let child = scope
                .launch(NativeLaunch {
                    id: id.clone(),
                    program: self.program.clone(),
                    args,
                    cwd,
                    environment,
                })
                .await?;
            if child.id != id {
                return Err(ProcessError::possible(ProcessErrorKind::Protocol));
            }
            let exit = async {
                child.exit.await.map_err(|mut e| {
                    e.effect = ProcessEffect::MayHaveStarted;
                    e.quiescence = ScopeState::Unknown;
                    e
                })
            };
            let (stdout, stderr, exit) = tokio::try_join!(
                read_pipe(child.stdout, self.limits.stdout_bytes),
                read_pipe(child.stderr, self.limits.stderr_bytes),
                exit
            )?;
            if scope
                .inspect(&id)
                .await
                .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                != ScopeState::Stopped
            {
                return Err(ProcessError::possible(ProcessErrorKind::ScopeUnknown));
            }
            Ok(NativeOutput {
                exit,
                stdout,
                stderr,
            })
        };
        let outcome = tokio::time::timeout_at(deadline, work)
            .await
            .unwrap_or_else(|_| Err(ProcessError::possible(ProcessErrorKind::Deadline)));
        match outcome {
            Ok(output) => {
                guard.armed = false;
                self.active
                    .lock()
                    .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                    .remove(&id);
                Ok(output)
            }
            Err(mut error) => {
                if error.effect == ProcessEffect::NotStarted {
                    guard.armed = false;
                    self.active
                        .lock()
                        .map_err(|_| ProcessError::possible(ProcessErrorKind::ScopeUnknown))?
                        .remove(&id);
                    return Err(error);
                }
                error.quiescence = self.cancel(&id).await.unwrap_or(ScopeState::Unknown);
                guard.armed = false;
                Err(error)
            }
        }
    }
}
impl Drop for NativeProcessPort {
    fn drop(&mut self) {
        if let Ok(active) = self.active.get_mut() {
            for (id, job) in active.iter() {
                job.scope.request_cancel(id);
            }
        }
    }
}
async fn read_pipe(mut pipe: Box<dyn ProcessPipe>, limit: usize) -> ProcessResult<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut empty = 0;
    let mut until_yield = 64;
    while let Some(chunk) = pipe.next_chunk().await.map_err(|mut e| {
        e.effect = ProcessEffect::MayHaveStarted;
        e.quiescence = ScopeState::Unknown;
        e
    })? {
        if chunk.is_empty() {
            empty += 1;
            if empty > 16 {
                return Err(ProcessError::possible(ProcessErrorKind::Protocol));
            }
        } else {
            empty = 0;
        }
        until_yield -= 1;
        if until_yield == 0 {
            tokio::task::yield_now().await;
            until_yield = 64;
        }
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(ProcessError::possible(ProcessErrorKind::OutputLimit));
        }
        bytes
            .try_reserve(chunk.len())
            .map_err(|_| ProcessError::possible(ProcessErrorKind::OutputLimit))?;
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
