//! Literal-argv commands. Numeric/signal facts are mechanical outcomes, never
//! business-success or exactly-once-effects claims. No inserted shell or retry.
use crate::{
    adapters::{
        contracts::*,
        host::capture_executable,
        journal::AdapterJournal,
        ledger::*,
        lifecycle::*,
        preparation::ConfiguredPreparation,
        profiles::{AdapterProfile, Capabilities, LiveDriver, Protocol},
        receipts::NativeTerminal,
        scope::*,
        transport::NativeExit,
    },
    decisions::SignalNumber,
    runner::{ports::*, records::*},
};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch},
    task::JoinHandle,
};
pub const PROFILE_NAME: &str = "literal-argv-v1";
pub fn profile() -> AdapterProfile {
    AdapterProfile {
        version: 1,
        harness: "command".into(),
        name: PROFILE_NAME.into(),
        executable_version: "operator-approved".into(),
        protocol: Protocol::Custom(PROFILE_NAME.into()),
        hosts: ["linux".into()].into(),
        capabilities: Capabilities {
            explicit_sessions: false,
            exact_skills: false,
            attributed_outcomes: false,
            inspection: true,
            cancellation: true,
            scoped_quiescence: true,
            task_reuse: false,
        },
    }
}
#[derive(Clone)]
pub struct CommandOptions {
    pub operations: usize,
    pub records: usize,
    pub output_bytes: usize,
    pub deadline: Duration,
    pub poll: Duration,
}
impl Default for CommandOptions {
    fn default() -> Self {
        Self {
            operations: 32,
            records: 100_000,
            output_bytes: 1024 * 1024,
            deadline: Duration::from_secs(10),
            poll: Duration::from_millis(100),
        }
    }
}
/// Private output only; never print it in ordinary diagnostics.
pub struct CommandOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
impl std::fmt::Debug for CommandOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CommandOutput([private bounded bytes])")
    }
}
/// Resolve ONLY the declared program against explicit cwd/PATH, then compare its
/// actual pinned identity. This is read-only and never probes/executes a program.
pub async fn resolve_executable(
    launch: LaunchBinding,
    program: String,
    environment: BTreeMap<String, String>,
) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        if program.is_empty() || program.contains('\0') {
            return Err("invalid literal command executable".into());
        }
        let path = PathBuf::from(&program);
        let path = if path.is_absolute() {
            path
        } else if path.components().count() > 1 {
            launch.directory.path.join(path)
        } else {
            let path = environment
                .get("PATH")
                .ok_or("bare command requires explicitly approved PATH")?;
            std::env::split_paths(path)
                .map(|path| {
                    if path.is_absolute() {
                        path
                    } else {
                        launch.directory.path.join(path)
                    }
                })
                .map(|path| path.join(&program))
                .find(|path| {
                    let Ok(meta) = std::fs::metadata(path) else {
                        return false;
                    };
                    if !meta.is_file() {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        meta.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                })
                .ok_or("declared command is unavailable in explicit PATH")?
        };
        let actual = capture_executable(&path, &launch.executable.version, 128 * 1024 * 1024)?;
        if actual != launch.executable {
            return Err("literal command resolves to a different approved executable".into());
        }
        Ok(())
    })
    .await
    .map_err(|_| "command executable binding worker failed")?
}
#[derive(Clone)]
enum Exit {
    Active,
    Known(NativeExit),
    LaunchFailed,
    Unknown,
}
struct Slot {
    binding: OperationBinding,
    native: Option<NativeBinding>,
    scope: ScopeReference,
    stopping: AtomicBool,
    admission: AdmissionFence,
    stop: watch::Sender<bool>,
    exit: watch::Sender<Exit>,
    stdout: Mutex<VecDeque<u8>>,
    stderr: Mutex<VecDeque<u8>>,
    job: Mutex<Option<JoinHandle<()>>>,
    permit: Mutex<Option<OwnedSemaphorePermit>>,
}
struct Native {
    slots: Mutex<BTreeMap<OperationKey, Arc<Slot>>>,
    options: CommandOptions,
}
impl Native {
    fn slot(&self, record: &OperationRecord) -> Result<Arc<Slot>> {
        let slots = self
            .slots
            .lock()
            .map_err(|_| "command native slots unavailable")?;
        let slot = slots
            .get(record.binding.key())
            .cloned()
            .ok_or("command native identity unavailable; do not replay")?;
        if !slot.binding.same_payload(&record.binding)
            || record.scope.as_ref() != Some(&slot.scope)
            || record
                .native
                .as_ref()
                .is_some_and(|native| Some(native) != slot.native.as_ref())
        {
            return Err("command native generation changed".into());
        }
        Ok(slot)
    }
    fn checkpoint(slot: &Slot, record: OperationRecord) -> Result<NativeCheckpoint> {
        let state = match slot.exit.borrow().clone() {
            Exit::Active => NativeState::Active,
            Exit::Unknown => NativeState::Unknown {
                reason: "command wait identity unavailable".into(),
            },
            Exit::LaunchFailed
                if slot.stopping.load(Ordering::SeqCst) || slot.admission.check().is_err() =>
            {
                NativeState::NeverStarted
            }
            Exit::LaunchFailed => NativeState::Completed {
                completion: Completion::Command { exit: None },
                terminal: NativeTerminal::LaunchFailure,
            },
            Exit::Known(_)
                if slot.stopping.load(Ordering::SeqCst) || slot.admission.check().is_err() =>
            {
                NativeState::Idle { continuable: false }
            }
            Exit::Known(exit) => {
                let (completion, terminal) = if let Some(code) = exit.code {
                    (
                        Completion::Command { exit: Some(code) },
                        NativeTerminal::CommandExit { exit: code },
                    )
                } else if let Some(signal) = exit.signal {
                    let signal = SignalNumber::new(signal)?;
                    (
                        Completion::CommandSignaled {
                            signal,
                            core_dumped: exit.core_dumped,
                        },
                        NativeTerminal::CommandSignal {
                            signal,
                            core_dumped: exit.core_dumped,
                        },
                    )
                } else {
                    return Err("unsupported attributable command termination".into());
                };
                NativeState::Completed {
                    completion,
                    terminal,
                }
            }
        };
        Ok(NativeCheckpoint {
            binding: record.binding,
            native: record.native,
            state,
        })
    }
    fn register(
        &self,
        record: &OperationRecord,
        native: Option<NativeBinding>,
        child: Option<ScopedChild>,
        permit: OwnedSemaphorePermit,
        admission: AdmissionFence,
    ) -> Result<()> {
        let scope = record.scope.clone().ok_or("command scope missing")?;
        let slot = Arc::new(Slot {
            binding: record.binding.clone(),
            native,
            scope,
            stopping: AtomicBool::new(false),
            stop: watch::channel(admission.check().is_err()).0,
            admission,
            exit: watch::channel(if child.is_some() {
                Exit::Active
            } else {
                Exit::LaunchFailed
            })
            .0,
            stdout: Mutex::new(VecDeque::new()),
            stderr: Mutex::new(VecDeque::new()),
            job: Mutex::new(None),
            permit: Mutex::new(Some(permit)),
        });
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| "command native slots unavailable")?;
        if slots.len() >= self.options.records || slots.contains_key(record.binding.key()) {
            return Err("command native retention exhausted or original still owned".into());
        }
        if let Some(mut child) = child {
            let stdout = child
                .child
                .stdout
                .take()
                .ok_or("command stdout must be piped")?;
            let stderr = child
                .child
                .stderr
                .take()
                .ok_or("command stderr must be piped")?;
            drop(child.child.stdin.take());
            let owner = slot.clone();
            let options = self.options.clone();
            let mut stop = slot.stop.subscribe();
            let job = tokio::spawn(async move {
                let out = tokio::spawn(drain(stdout, owner.clone(), false, options.output_bytes));
                let err = tokio::spawn(drain(stderr, owner.clone(), true, options.output_bytes));
                let status = tokio::select! {biased;_=async{let _=stop.wait_for(|value|*value).await;}=>{let _=child.child.start_kill();child.child.wait().await},status=child.child.wait()=>status};
                owner.exit.send_replace(
                    status
                        .map(|status| Exit::Known(NativeExit::from_status(status)))
                        .unwrap_or(Exit::Unknown),
                );
                let deadline = tokio::time::Instant::now() + options.deadline;
                for mut job in [out, err] {
                    if tokio::time::timeout_at(deadline, &mut job).await.is_err() {
                        job.abort();
                        let _ = job.await;
                    }
                }
            });
            *slot.job.lock().unwrap() = Some(job);
        } else {
            slot.permit.lock().unwrap().take();
        }
        slots.insert(record.binding.key().clone(), slot);
        Ok(())
    }
    async fn release(&self, record: &OperationRecord) -> Result<()> {
        let slot = self.slot(record)?;
        if matches!(*slot.exit.borrow(), Exit::Active | Exit::Unknown) {
            return Err("command process remains unproven".into());
        }
        slot.permit.lock().unwrap().take();
        let job = slot.job.lock().unwrap().take();
        if let Some(mut job) = job
            && tokio::time::timeout(self.options.deadline, &mut job)
                .await
                .is_err()
        {
            job.abort();
            let _ = job.await;
        }
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| "command native slots unavailable")?;
        if slots
            .get(record.binding.key())
            .is_some_and(|current| Arc::ptr_eq(current, &slot))
        {
            slots.remove(record.binding.key());
        }
        Ok(())
    }
}
async fn drain(
    mut input: impl tokio::io::AsyncRead + Unpin,
    slot: Arc<Slot>,
    stderr: bool,
    limit: usize,
) {
    let mut buffer = [0; 8192];
    let mut batches = 0usize;
    while let Ok(count) = input.read(&mut buffer).await {
        if count == 0 {
            break;
        }
        if let Ok(mut tail) = if stderr {
            slot.stderr.lock()
        } else {
            slot.stdout.lock()
        } {
            for byte in &buffer[..count] {
                if tail.len() == limit {
                    tail.pop_front();
                }
                tail.push_back(*byte);
            }
        }
        batches = batches.wrapping_add(1);
        if batches.is_multiple_of(32) {
            tokio::task::yield_now().await;
        }
    }
}
impl NativeControl for Native {
    fn inspect(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        if matches!(
            record.stage,
            OperationStage::Quiescent { continuable: false } | OperationStage::ProvenUnstarted
        ) && let Some(proof) = &record.stop_proof
        {
            let native = proof.native.clone();
            return Box::pin(async move { Ok(native) });
        }
        let slot = self.slot(&record);
        Box::pin(async move {
            let slot = slot?;
            Self::checkpoint(&slot, record)
        })
    }
    fn cancel(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        if matches!(
            record.stage,
            OperationStage::Quiescent { continuable: false } | OperationStage::ProvenUnstarted
        ) && let Some(proof) = &record.stop_proof
        {
            let native = proof.native.clone();
            return Box::pin(async move { Ok(native) });
        }
        let slot = self.slot(&record);
        if let Ok(slot) = &slot {
            slot.stopping.store(true, Ordering::SeqCst);
            slot.stop.send_replace(true);
        }
        Box::pin(async move {
            let slot = slot?;
            let mut exit = slot.exit.subscribe();
            let _ = tokio::time::timeout(
                self.options.deadline,
                exit.wait_for(|exit| !matches!(exit, Exit::Active)),
            )
            .await;
            Self::checkpoint(&slot, record)
        })
    }
}
#[derive(Clone)]
pub struct CommandDriver(Arc<Inner>);
struct Inner {
    journal: Arc<AdapterJournal>,
    scope: Arc<dyn ExecutionScope>,
    preparation: Arc<ConfiguredPreparation>,
    native: Arc<Native>,
    coordinator: ScopeCoordinator,
    records: Mutex<BTreeMap<OperationKey, OperationRecord>>,
    monitors: Mutex<BTreeMap<OperationKey, JoinHandle<()>>>,
    permits: Arc<Semaphore>,
    options: CommandOptions,
    closing: AtomicBool,
}
impl CommandDriver {
    pub fn new(
        journal: Arc<AdapterJournal>,
        scope: Arc<dyn ExecutionScope>,
        preparation: Arc<ConfiguredPreparation>,
        host: String,
        options: CommandOptions,
    ) -> Result<Self> {
        if options.operations == 0
            || options.records < options.operations
            || options.output_bytes == 0
            || options.deadline.is_zero()
            || options.poll.is_zero()
            || tokio::time::Instant::now()
                .checked_add(options.deadline)
                .is_none()
            || tokio::time::Instant::now()
                .checked_add(options.poll)
                .is_none()
        {
            return Err("invalid command bounds".into());
        }
        let native = Arc::new(Native {
            slots: Mutex::new(BTreeMap::new()),
            options: options.clone(),
        });
        let coordinator = ScopeCoordinator::new(
            journal.clone(),
            Some(scope.clone()),
            native.clone(),
            host,
            options.deadline,
            options.records,
        )?;
        Ok(Self(Arc::new(Inner {
            journal,
            scope,
            preparation,
            native,
            coordinator,
            records: Mutex::new(BTreeMap::new()),
            monitors: Mutex::new(BTreeMap::new()),
            permits: Arc::new(Semaphore::new(options.operations)),
            options,
            closing: AtomicBool::new(false),
        })))
    }
    fn record(&self, control: &ExecutionControl) -> Result<OperationRecord> {
        control.validate()?;
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "command bindings unavailable")?;
        let record = records
            .get(&control.key)
            .ok_or("command requires prepared durable binding")?;
        if record.binding.epoch() != control.epoch {
            return Err("stale command controller epoch".into());
        }
        Ok(record.clone())
    }
    fn start_owned(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
        reattach: bool,
    ) -> PortFuture<'_, Evidence> {
        let record = self.record(&request.control());
        let ticket = record.as_ref().map_err(Clone::clone).and_then(|record| {
            if matches!(record.stage, OperationStage::Completed { .. }) || reattach {
                Ok(None)
            } else {
                {
                    let mut slots = self
                        .0
                        .native
                        .slots
                        .lock()
                        .map_err(|_| "command native slots unavailable")?;
                    if let Some(old) = slots.get(&request.key) {
                        if record.stage != OperationStage::ProvenUnstarted
                            || !old.binding.same_payload(&record.binding)
                            || record.scope.as_ref() != Some(&old.scope)
                            || old.native.is_some()
                            || !matches!(*old.exit.borrow(), Exit::LaunchFailed)
                        {
                            return Err(
                                "original command still owned; inspect instead of invoking".into(),
                            );
                        }
                        old.permit.lock().unwrap().take();
                        slots.remove(&request.key);
                    }
                }
                self.0
                    .coordinator
                    .reserve_admission(record.binding.clone())
                    .map(Some)
            }
        });
        let tracked = ticket
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|_| self.0.coordinator.track_generation(request.control()));
        let owner = self.clone();
        Box::pin(async move {
            let record = record?;
            let ticket = ticket?;
            let checked = record.clone();
            let original = request.clone();
            tokio::task::spawn_blocking(move || checked.binding.verify(&original, &checked.launch))
                .await
                .map_err(|_| "command binding worker failed")??;
            if let OperationStage::Completed { completion, .. } = record.stage {
                return Ok(Evidence::Completed(completion));
            }
            let tracked = tracked?;
            if reattach {
                if matches!(record.stage, OperationStage::Quiescent { .. }) {
                    return Err(
                        "terminated command is nonresumable; invocation will not be repeated"
                            .into(),
                    );
                }
                if owner.0.native.slot(&record).is_err() {
                    return Ok(Evidence::Unknown(
                        "original command identity unavailable; do not replay".into(),
                    ));
                }
                owner.monitor(request.clone(), events, tracked.clone())?;
                return tracked.inspect().await;
            }
            let ticket = ticket.ok_or("command admission missing")?;
            let record = tracked
                .admission_record()
                .await?
                .ok_or("command evidence disappeared")?;
            let result = owner
                .launch(request.clone(), record, ticket, events, tracked.clone())
                .await;
            if result.is_err() {
                let _ = tracked.stop().await;
            }
            result
        })
    }
    async fn launch(
        &self,
        request: DispatchRequest,
        mut record: OperationRecord,
        ticket: AdmissionFence,
        events: mpsc::Sender<Delivery>,
        tracked: ScopedControl,
    ) -> Result<Evidence> {
        ticket.check()?;
        if self.0.closing.load(Ordering::SeqCst) {
            return Err("command driver closing".into());
        }
        let permit = self
            .0
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| "command live operation capacity exhausted")?;
        let RequestKind::Command { argv } = &request.kind else {
            return Err("command adapter requires command intent".into());
        };
        if argv.is_empty() || argv.iter().any(|arg| arg.contains('\0')) {
            return Err("invalid literal command argv".into());
        }
        self.0
            .preparation
            .identities()
            .verify(record.launch.clone())
            .await
            .map_err(|_| "command executable/cwd identity changed")?;
        let environment = self
            .0
            .preparation
            .environments()
            .resolve(&record.launch)
            .await?
            .into_environment()
            .into_values();
        resolve_executable(record.launch.clone(), argv[0].clone(), environment.clone()).await?;
        ticket.check()?;
        let scope = self
            .0
            .scope
            .prepare(record.binding.clone(), record.launch.clone())
            .await?;
        scope.verify(&record.binding)?;
        ticket.check()?;
        record = self
            .0
            .journal
            .admit(request.key.clone(), request.epoch, scope.clone())
            .await?;
        self.bind_prepared(record.clone())?;
        ticket.enter()?;
        match self
            .0
            .scope
            .spawn(
                scope.clone(),
                SpawnSpec {
                    argv0: argv[0].clone(),
                    executable: record.launch.executable.path.clone(),
                    arguments: argv[1..].to_vec(),
                    directory: record.launch.directory.path.clone(),
                    environment: SecretEnvironment::new(environment)?,
                },
            )
            .await
        {
            Ok(child) => {
                if child.scope != scope {
                    let _ = self.0.scope.stop(scope).await;
                    return Err("command scope provider returned foreign child".into());
                }
                let native = NativeBinding {
                    scope,
                    process: Some(ProcessIdentity {
                        pid: child
                            .child
                            .id()
                            .ok_or("command child identity unavailable")?,
                        generation: child.scope.native_generation.clone(),
                    }),
                    session: None,
                    session_file: None,
                    request_reference: None,
                };
                self.0.native.register(
                    &record,
                    Some(native.clone()),
                    Some(child),
                    permit,
                    ticket.clone(),
                )?;
                record = self
                    .0
                    .journal
                    .accepted(request.key.clone(), request.epoch, native)
                    .await?;
                self.bind_prepared(record)?;
                self.monitor(request, events, tracked)?;
                Ok(Evidence::Running)
            }
            Err(SpawnFailure::NeverLaunched) => {
                self.0
                    .native
                    .register(&record, None, None, permit, ticket.clone())?;
                let evidence = tracked.inspect().await?;
                if matches!(evidence, Evidence::Completed(_))
                    && let Some(record) = tracked.record().await?
                {
                    self.bind_prepared(record.clone())?;
                    let _ = self.0.native.release(&record).await;
                    let _ = self.0.coordinator.forget_completed(&request.key);
                    self.deliver(request.clone(), events)?;
                }
                Ok(evidence)
            }
            Err(SpawnFailure::Uncertain) => Ok(Evidence::Unknown(
                "command spawn acceptance uncertain; invocation will not be repeated".into(),
            )),
        }
    }
    fn deliver(&self, request: DispatchRequest, events: mpsc::Sender<Delivery>) -> Result<()> {
        let mut jobs = self
            .0
            .monitors
            .lock()
            .map_err(|_| "command receipts unavailable")?;
        if jobs.len() >= self.0.options.records {
            return Err("command receipt retention exhausted".into());
        }
        if let Some(old) = jobs.remove(&request.key) {
            old.abort();
        }
        let owner = self.clone();
        jobs.insert(
            request.key.clone(),
            tokio::spawn(async move {
                let _ = owner
                    .0
                    .journal
                    .deliver(request.key.clone(), request.epoch, events)
                    .await;
                if let Ok(mut jobs) = owner.0.monitors.lock() {
                    jobs.remove(&request.key);
                }
            }),
        );
        Ok(())
    }
    fn monitor(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
        tracked: ScopedControl,
    ) -> Result<()> {
        let mut monitors = self
            .0
            .monitors
            .lock()
            .map_err(|_| "command monitors unavailable")?;
        if let Some(job) = monitors.remove(&request.key) {
            job.abort();
        }
        if monitors.len() >= self.0.options.records {
            return Err("command monitor retention exhausted".into());
        }
        let owner = self.clone();
        monitors.insert(
            request.key.clone(),
            tokio::spawn(async move {
                loop {
                    match tracked.inspect().await {
                        Ok(Evidence::Completed(_)) => {
                            if let Ok(Some(record)) = tracked.record().await {
                                let _ = owner.bind_prepared(record.clone());
                                let _ = owner.0.native.release(&record).await;
                                let _ = owner.0.coordinator.forget_completed(&request.key);
                            }
                            let _ = owner
                                .0
                                .journal
                                .deliver(request.key.clone(), request.epoch, events)
                                .await;
                            owner
                                .0
                                .monitors
                                .lock()
                                .ok()
                                .map(|mut jobs| jobs.remove(&request.key));
                            break;
                        }
                        Ok(Evidence::Suspended | Evidence::NeverStarted) | Err(_) => break,
                        _ => {}
                    }
                    tokio::time::sleep(owner.0.options.poll).await;
                }
            }),
        );
        Ok(())
    }
    fn control(&self, control: ExecutionControl, stop: bool) -> ControlFuture {
        if let Err(error) = control.validate() {
            return Box::pin(async move { Err(error) });
        }
        if control.key.run != self.0.preparation.header().run {
            return Box::pin(async { Err("foreign command control".into()) });
        }
        if self
            .0
            .records
            .lock()
            .is_ok_and(|records| !records.contains_key(&control.key))
        {
            let journal = self.0.journal.clone();
            return Box::pin(async move { journal.evidence(control.key).await });
        }
        let checked = self.record(&control);
        if let Ok(record) = &checked
            && matches!(record.stage, OperationStage::Completed { .. })
        {
            let evidence = record.evidence();
            return Box::pin(async move { Ok(evidence) });
        }
        let tracked = checked
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|_| self.0.coordinator.track_generation(control));
        let bound = tracked.as_ref().map_err(Clone::clone).map(|tracked| {
            if stop {
                tracked.stop()
            } else {
                tracked.inspect()
            }
        });
        let owner = self.clone();
        Box::pin(async move {
            checked?;
            let tracked = tracked?;
            let mut result = bound?.await;
            // Stop effects were already attempted independently. Reinspect only
            // the captured generation while an in-flight admission acknowledgement
            // catches up; do not replay a command or a cancellation request.
            if stop
                && !matches!(
                    result,
                    Ok(Evidence::Suspended | Evidence::NeverStarted | Evidence::Completed(_))
                )
            {
                let deadline = tokio::time::Instant::now() + owner.0.options.deadline;
                loop {
                    tracked.check()?;
                    if tokio::time::Instant::now() >= deadline {
                        break;
                    }
                    tokio::time::sleep(owner.0.options.poll).await;
                    match tokio::time::timeout_at(deadline, tracked.inspect()).await {
                        Ok(next) => result = next,
                        Err(_) => break,
                    }
                    if matches!(
                        result,
                        Ok(Evidence::Suspended | Evidence::NeverStarted | Evidence::Completed(_))
                    ) {
                        break;
                    }
                }
            }
            let evidence = result?;
            if stop
                && matches!(evidence, Evidence::Suspended | Evidence::NeverStarted)
                && let Some(record) = tracked.record().await?
            {
                owner.bind_prepared(record.clone())?;
                let _ = owner.0.native.release(&record).await;
            }
            Ok(evidence)
        })
    }
    pub fn output(&self, key: &OperationKey) -> Result<CommandOutput> {
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "command bindings unavailable")?;
        let record = records.get(key).ok_or("unknown command")?;
        let slot = self.0.native.slot(record)?;
        let stdout = slot
            .stdout
            .lock()
            .map_err(|_| "command stdout unavailable")?
            .iter()
            .copied()
            .collect();
        let stderr = slot
            .stderr
            .lock()
            .map_err(|_| "command stderr unavailable")?
            .iter()
            .copied()
            .collect();
        Ok(CommandOutput { stdout, stderr })
    }
    /// Explicit native-owner cleanup after runner and ServiceOwner shutdown.
    pub async fn close(&self) -> Result<Vec<OperationKey>> {
        self.0.closing.store(true, Ordering::SeqCst);
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "command bindings unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let slots = self
            .0
            .native
            .slots
            .lock()
            .map_err(|_| "command native slots unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        // Host shutdown is broader than a controller call: record interruption
        // before ANY physical stop, even if the last controller is now stale.
        for slot in &slots {
            slot.stopping.store(true, Ordering::SeqCst);
            slot.stop.send_replace(true);
        }
        let mut uncertain = Vec::new();
        for record in records {
            let control = ExecutionControl {
                key: record.binding.key().clone(),
                epoch: record.binding.epoch(),
            };
            if !matches!(
                self.control(control, true).await,
                Ok(Evidence::Completed(_) | Evidence::Suspended | Evidence::NeverStarted)
            ) {
                uncertain.push(record.binding.key().clone());
                // Retain the exact original scope target. Storage/epoch failure
                // may prevent a durable pause proof, but cannot skip host cleanup.
                if let Some(scope) = record.scope {
                    let _ = tokio::join!(
                        tokio::time::timeout(
                            self.0.options.deadline,
                            self.0.scope.close_admission(scope.clone())
                        ),
                        tokio::time::timeout(self.0.options.deadline, self.0.scope.stop(scope))
                    );
                }
            }
        }
        let jobs = std::mem::take(
            &mut *self
                .0
                .monitors
                .lock()
                .map_err(|_| "command monitors unavailable")?,
        );
        for (_, job) in jobs {
            job.abort();
            let _ = job.await;
        }
        for slot in slots {
            let job = slot.job.lock().unwrap().take();
            if let Some(mut job) = job
                && tokio::time::timeout(self.0.options.deadline, &mut job)
                    .await
                    .is_err()
            {
                job.abort();
                let _ = job.await;
                if !uncertain.contains(slot.binding.key()) {
                    uncertain.push(slot.binding.key().clone());
                }
            }
        }
        Ok(uncertain)
    }
}
impl LiveDriver for CommandDriver {
    fn bind_prepared(&self, record: OperationRecord) -> Result<()> {
        if record.launch.adapter != "command"
            || record.launch.profile != PROFILE_NAME
            || record.binding.key().run != self.0.preparation.header().run
        {
            return Err("foreign prepared command".into());
        }
        if !matches!(record.stage, OperationStage::Completed { .. }) {
            self.0.coordinator.remember(record.clone())?;
        }
        let mut records = self
            .0
            .records
            .lock()
            .map_err(|_| "command bindings unavailable")?;
        if let Some(old) = records.get(record.binding.key()) {
            if !old.binding.same_payload(&record.binding)
                || old.binding.epoch() > record.binding.epoch()
                || old.revision > record.revision
            {
                return Err("command binding regressed".into());
            }
        } else if records.len() >= self.0.options.records {
            return Err("command identity retention exhausted".into());
        }
        records.insert(record.binding.key().clone(), record);
        Ok(())
    }
}
impl ExecutionPort for CommandDriver {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.start_owned(request, events, false)
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.start_owned(request, events, true)
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.control(control, false)
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.control(control, true)
    }
}
