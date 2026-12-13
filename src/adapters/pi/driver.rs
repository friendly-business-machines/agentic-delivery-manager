//! Explicit Pi driver. Register only through whole-workflow preparation and wrap
//! that port in ServicePort. Native observation here never schedules graph nodes.
use super::{
    control::PiNativeControl,
    profile::PiRpcProfile,
    sessions,
    turn::{PiTurnOwner, TurnConfig},
};
use crate::{
    adapters::{
        journal::AdapterJournal, ledger::*, lifecycle::*, preparation::ConfiguredPreparation,
        profiles::LiveDriver, scope::*, transport::*,
    },
    runner::{ports::*, records::*},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    task::JoinHandle,
};
#[derive(Clone)]
pub struct PiDriver(Arc<Inner>);
#[derive(Clone)]
pub struct PiOptions {
    pub operations: usize,
    pub records: usize,
    pub setup: Duration,
    pub poll: Duration,
    pub transport: TransportOptions,
}
impl Default for PiOptions {
    fn default() -> Self {
        Self {
            operations: 32,
            records: 100_000,
            setup: Duration::from_secs(10),
            poll: Duration::from_millis(100),
            transport: TransportOptions::default(),
        }
    }
}
struct Peer {
    _permit: Option<OwnedSemaphorePermit>,
    peer: RpcPeer,
    owner: Option<RpcOwner>,
    turn: Option<PiTurnOwner>,
    monitor: Option<JoinHandle<()>>,
}
struct Inner {
    journal: Arc<AdapterJournal>,
    scope: Arc<dyn ExecutionScope>,
    native: Arc<PiNativeControl>,
    coordinator: ScopeCoordinator,
    preparation: Arc<ConfiguredPreparation>,
    options: PiOptions,
    capacity: Arc<Semaphore>,
    auth_writes: Arc<tokio::sync::Mutex<()>>,
    closing: std::sync::atomic::AtomicBool,
    records: Mutex<BTreeMap<OperationKey, OperationRecord>>,
    peers: Mutex<BTreeMap<OperationKey, Peer>>,
}
impl PiDriver {
    /// Pure construction: no spawning, credential resolution, journal creation or
    /// factory loading. The caller supplies every trusted integration explicitly.
    pub fn new(
        journal: Arc<AdapterJournal>,
        scope: Arc<dyn ExecutionScope>,
        preparation: Arc<ConfiguredPreparation>,
        host: String,
        options: PiOptions,
    ) -> Result<Self> {
        options
            .transport
            .validate()
            .map_err(|_| "invalid Pi transport bounds")?;
        if options.operations == 0
            || options.records < options.operations
            || options.setup.is_zero()
            || options.poll.is_zero()
            || tokio::time::Instant::now()
                .checked_add(options.setup)
                .is_none()
            || tokio::time::Instant::now()
                .checked_add(options.poll)
                .is_none()
        {
            return Err("invalid Pi driver bounds".into());
        }
        let native = Arc::new(PiNativeControl::new(options.operations, options.setup)?);
        let coordinator = ScopeCoordinator::new(
            journal.clone(),
            Some(scope.clone()),
            native.clone(),
            host,
            options.setup,
            options.records,
        )?;
        Ok(Self(Arc::new(Inner {
            journal,
            scope,
            native,
            coordinator,
            preparation,
            capacity: Arc::new(Semaphore::new(options.operations)),
            auth_writes: Arc::new(tokio::sync::Mutex::new(())),
            closing: std::sync::atomic::AtomicBool::new(false),
            options,
            records: Mutex::new(BTreeMap::new()),
            peers: Mutex::new(BTreeMap::new()),
        })))
    }
    fn record(&self, key: &OperationKey, epoch: u64) -> Result<OperationRecord> {
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "Pi records unavailable")?;
        let record = records
            .get(key)
            .ok_or("Pi operation requires prepared durable binding")?;
        if record.binding.epoch() != epoch {
            return Err("stale Pi driver controller epoch".into());
        }
        Ok(record.clone())
    }
    async fn current(&self, key: &OperationKey, epoch: u64) -> Result<OperationRecord> {
        let record = self
            .0
            .journal
            .snapshot()
            .await?
            .operations
            .get(&key.operation)
            .cloned()
            .ok_or("Pi operation evidence missing")?;
        if record.binding.key() != key || record.binding.epoch() != epoch {
            return Err("Pi operation ownership changed".into());
        }
        self.bind_prepared(record.clone())?;
        Ok(record)
    }
    fn invoke(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
        reattach: bool,
    ) -> PortFuture<'_, Evidence> {
        let record = self.record(&request.key, request.epoch);
        let ticket = record.as_ref().map_err(Clone::clone).and_then(|record| {
            if record.binding.visit() != &request.visit {
                return Err("Pi visit changed".into());
            }
            if matches!(record.stage, OperationStage::Completed { .. })
                || (reattach
                    && matches!(
                        record.stage,
                        OperationStage::Running
                            | OperationStage::Admitting
                            | OperationStage::Unknown { .. }
                    ))
            {
                Ok(None)
            } else if reattach && matches!(record.stage, OperationStage::Quiescent { .. }) {
                let mut peers = self.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
                if let Some(peer) = peers.get(&request.key) {
                    if peer.peer.exit().is_none()
                        || Some(peer.peer.scope()) != record.scope.as_ref()
                    {
                        return Err("original Pi child must be retired before continuation".into());
                    }
                    self.0.native.forget_closed(record)?;
                }
                if let Some(peer) = peers.remove(&request.key)
                    && let Some(job) = peer.monitor
                {
                    job.abort();
                }
                self.0.coordinator.reserve_continuation(record).map(Some)
            } else {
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
                .map_err(|_| "Pi request binding worker failed")??;
            if let OperationStage::Completed { completion, .. } = record.stage {
                return Ok(Evidence::Completed(completion));
            }
            let Some(ticket) = ticket else {
                if !owner
                    .0
                    .peers
                    .lock()
                    .map_err(|_| "Pi peers unavailable")?
                    .contains_key(&request.key)
                {
                    return Ok(Evidence::Unknown(
                        "Pi native connection unavailable; do not replay".into(),
                    ));
                }
                let tracked = tracked?;
                owner.monitor(request.clone(), events, tracked.clone())?;
                return tracked.inspect().await;
            };
            let tracked = tracked?;
            let current = tracked
                .admission_record()
                .await?
                .ok_or("prepared Pi evidence disappeared")?;
            if !current.binding.same_payload(&record.binding) || current.launch != record.launch {
                return Err("prepared Pi launch binding changed".into());
            }
            let result = owner
                .launch(request.clone(), current, ticket, events, tracked.clone())
                .await;
            if result.is_err() {
                let _ = tracked.stop().await;
                if let Ok(Some(scope)) = tracked.retained_scope() {
                    let _ = owner.retire(&request.key, &scope).await;
                }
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
        if self.0.closing.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Pi driver closing".into());
        }
        let permit = self
            .0
            .capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| "Pi live process capacity exhausted")?;
        self.0
            .preparation
            .identities()
            .verify(record.launch.clone())
            .await
            .map_err(|_| "Pi launch identity changed")?;
        let environment = self
            .0
            .preparation
            .environments()
            .resolve(&record.launch)
            .await?
            .into_environment();
        let mut values = environment.into_values();
        let material = values.remove(super::oauth::CARRIER);
        let lease = if record.launch.profile == super::profile::OAUTH_LOW_PROFILE {
            Some(super::oauth::AccessLease::parse(
                material
                    .ok_or("explicit subscription access lease required")?
                    .as_bytes(),
            )?)
        } else {
            if material.is_some() {
                return Err("subscription lease requires its explicit profile".into());
            }
            None
        };
        let environment = crate::adapters::scope::SecretEnvironment::new(values)?;
        if !record.continuations.is_empty()
            || matches!(record.stage, OperationStage::Quiescent { .. })
        {
            sessions::inspect_retained_input(&record).await?;
        } else {
            record = sessions::prepare(self.0.journal.clone(), request.key.clone(), request.epoch)
                .await?;
        }
        let plan = record
            .pi_session
            .as_ref()
            .ok_or("Pi owned session missing")?
            .plan
            .clone();
        let expected = plan.expectation(&record.launch)?;
        let RequestKind::Agent { skills, .. } = &request.kind else {
            return Err("Pi driver requires agent request".into());
        };
        let names = skills.keys().cloned().collect::<Vec<_>>();
        let paths = self
            .0
            .preparation
            .resources()
            .selection(&names)?
            .into_iter()
            .map(|skill| skill.skill_file)
            .collect::<Vec<_>>();
        let profile = PiRpcProfile::for_launch(&record.launch)?;
        let arguments =
            profile.arguments(&record.launch, &plan.layout(), &plan.native_id, &paths)?;
        if let Some(lease) = lease {
            let guard = self.0.auth_writes.clone().lock_owned().await;
            ticket.check()?;
            sessions::install_access(record.clone(), lease, guard).await?;
            ticket.check()?;
        }
        ticket.check()?;
        let scope = self
            .0
            .scope
            .prepare(record.binding.clone(), record.launch.clone())
            .await?;
        scope.verify(&record.binding)?;
        ticket.check()?;
        record = if matches!(record.stage, OperationStage::Quiescent { .. }) {
            self.0
                .journal
                .admit_continuation(
                    request.key.clone(),
                    request.epoch,
                    record.revision,
                    scope.clone(),
                )
                .await?
        } else {
            self.0
                .journal
                .admit(request.key.clone(), request.epoch, scope.clone())
                .await?
        };
        self.bind_prepared(record.clone())?;
        ticket.enter()?;
        let child = self
            .0
            .scope
            .spawn(
                scope.clone(),
                SpawnSpec {
                    argv0: record
                        .launch
                        .executable
                        .path
                        .to_str()
                        .ok_or("Pi executable path is not UTF-8")?
                        .into(),
                    executable: record.launch.executable.path.clone(),
                    arguments,
                    directory: record.launch.directory.path.clone(),
                    environment: plan.layout().environment(environment)?,
                },
            )
            .await?;
        if child.scope != scope {
            let _ = self.0.scope.stop(scope).await;
            return Err("Pi scope provider returned a foreign child".into());
        }
        let (peer, stream, owner) = RpcPeer::attach(child, self.0.options.transport.clone())
            .map_err(|_| "Pi scoped transport unavailable")?;
        {
            let mut peers = self.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
            if peers.len() >= self.0.options.records || peers.contains_key(&request.key) {
                return Err("Pi live process capacity exhausted or original peer retained".into());
            }
            peers.insert(
                request.key.clone(),
                Peer {
                    _permit: Some(permit),
                    peer: peer.clone(),
                    owner: Some(owner),
                    turn: None,
                    monitor: None,
                },
            );
        }
        let native = NativeBinding {
            scope,
            process: Some(ProcessIdentity {
                pid: peer.process_id(),
                generation: peer.scope().native_generation.clone(),
            }),
            session: Some(plan.native_id.clone()),
            session_file: Some(plan.file()),
            request_reference: None,
        };
        record = self
            .0
            .journal
            .accepted(request.key.clone(), request.epoch, native.clone())
            .await?;
        self.bind_prepared(record.clone())?;
        self.0
            .native
            .register(
                record.clone(),
                Arc::new(request.clone()),
                peer.clone(),
                expected.clone(),
                InputGate::new(),
            )
            .await?;
        profile
            .handshake(
                &peer,
                &expected,
                self.0.preparation.resources(),
                &names,
                self.0.options.setup,
            )
            .await?;
        ticket.check()?;
        let history_cursor = record.history_baseline().and_then(|seal| seal.leaf.clone());
        let (config, subscription) = (
            TurnConfig {
                request: request.clone(),
                record,
                journal: self.0.journal.clone(),
                native,
                history_cursor,
                prompt_bytes: self.0.options.transport.record_bytes,
                admission: InputGate::new(),
            },
            stream,
        );
        let (mut client, turn) = self.0.native.start_turn(config, subscription).await?;
        self.0
            .peers
            .lock()
            .map_err(|_| "Pi peers unavailable")?
            .get_mut(&request.key)
            .ok_or("Pi peer replaced")?
            .turn = Some(turn);
        let record = self.current(&request.key, request.epoch).await?;
        self.bind_prepared(record)?;
        self.monitor(request.clone(), events, tracked)?;
        tokio::time::timeout(self.0.options.setup, async {
            loop {
                let snapshot = client.snapshot();
                if let Some(problem) = snapshot.problem {
                    return Ok(Evidence::Unknown(problem));
                }
                if snapshot.acceptance.is_some() {
                    return Ok(Evidence::Running);
                }
                client.changed().await?;
            }
        })
        .await
        .map_err(|_| "Pi initial acceptance deadline; inspect without replay")?
    }
    fn monitor(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
        tracked: ScopedControl,
    ) -> Result<()> {
        let mut peers = self.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
        let peer = peers
            .get_mut(&request.key)
            .ok_or("Pi native connection unavailable")?;
        if let Some(job) = peer.monitor.take() {
            job.abort();
        }
        let owner = self.clone();
        peer.monitor = Some(tokio::spawn(async move {
            loop {
                match tracked.inspect().await {
                    Ok(Evidence::Completed(_)) => {
                        if let Ok(Some(scope)) = tracked.retained_scope() {
                            let _ = owner.retire(&request.key, &scope).await;
                        }
                        if let Ok(Some(mut record)) = tracked.record().await {
                            if sessions::inspect_retained_input(&record).await.is_ok()
                                && let Ok(sealed) =
                                    sessions::checkpoint(owner.0.journal.clone(), record.clone())
                                        .await
                            {
                                let _ = owner.bind_prepared(sealed.clone());
                                record = sealed;
                            }
                            // Completion evidence is independent of eligibility
                            // to reuse history. Cache the durable receipt even if
                            // a history checkpoint was correctly refused.
                            let _ = owner.bind_prepared(record.clone());
                            if owner.0.native.forget_closed(&record).is_ok() {
                                let _ = owner.0.coordinator.forget_completed(&request.key);
                            }
                        }
                        let _ = owner
                            .0
                            .journal
                            .deliver(request.key.clone(), request.epoch, events)
                            .await;
                        if let Ok(mut peers) = owner.0.peers.lock()
                            && peers
                                .get(&request.key)
                                .is_some_and(|peer| peer.peer.exit().is_some())
                        {
                            peers.remove(&request.key);
                        }
                        break;
                    }
                    Ok(Evidence::Suspended | Evidence::NeverStarted) => break,
                    Err(_) => break,
                    _ => {}
                }
                tokio::time::sleep(owner.0.options.poll).await;
            }
        }));
        Ok(())
    }
    async fn retire(&self, key: &OperationKey, expected: &ScopeReference) -> Result<()> {
        let (owner, turn) = {
            let mut peers = self.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
            if let Some(peer) = peers.get_mut(key) {
                if peer.peer.scope() != expected {
                    return Err("Pi retirement target superseded".into());
                }
                (peer.owner.take(), peer.turn.take())
            } else {
                (None, None)
            }
        };
        let _ = tokio::join!(
            tokio::time::timeout(
                self.0.options.setup,
                self.0.scope.close_admission(expected.clone())
            ),
            tokio::time::timeout(self.0.options.setup, self.0.scope.stop(expected.clone()))
        );
        if let Some(owner) = owner {
            let _ = owner.close().await;
        }
        if let Some(turn) = turn {
            turn.close().await;
        }
        if let Ok(mut peers) = self.0.peers.lock()
            && let Some(peer) = peers.get_mut(key)
            && peer.peer.scope() == expected
            && peer.peer.exit().is_some()
        {
            peer._permit.take();
        }
        Ok(())
    }
    fn control(&self, control: ExecutionControl, stop: bool) -> ControlFuture {
        if let Err(error) = control.validate() {
            return Box::pin(async move { Err(error) });
        }
        if control.key.run != self.0.preparation.header().run {
            return Box::pin(async { Err("foreign Pi control".into()) });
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
        let checked = control
            .validate()
            .and_then(|_| self.record(&control.key, control.epoch));
        if let Ok(record) = &checked
            && matches!(record.stage, OperationStage::Completed { .. })
        {
            let evidence = record.evidence();
            return Box::pin(async move { Ok(evidence) });
        }
        let tracked = checked
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|_| self.0.coordinator.track_generation(control.clone()));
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
            let evidence = bound?.await?;
            if stop && evidence == Evidence::Suspended {
                if let Some(scope) = tracked.retained_scope()? {
                    owner.retire(&control.key, &scope).await?;
                }
                // Reaping and the second probe retain the SAME captured fence.
                let evidence = tracked.stop().await?;
                let mut record = tracked
                    .record()
                    .await?
                    .ok_or("Pi stop evidence disappeared")?;
                if matches!(
                    record.stage,
                    OperationStage::Quiescent { continuable: true }
                ) {
                    record = sessions::checkpoint(owner.0.journal.clone(), record).await?;
                }
                owner.bind_prepared(record.clone())?;
                // Reaped idle/noncontinuable pipes must not consume the only
                // native slot needed by a runtime handler. Durable evidence stays.
                if owner.0.native.forget_closed(&record).is_ok() {
                    let peer = {
                        let mut peers = owner.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
                        if peers.get(&control.key).is_some_and(|peer| {
                            peer.peer.exit().is_some()
                                && Some(peer.peer.scope()) == record.scope.as_ref()
                        }) {
                            peers.remove(&control.key)
                        } else {
                            None
                        }
                    };
                    if let Some(peer) = peer
                        && let Some(job) = peer.monitor
                    {
                        job.abort();
                        let _ = job.await;
                    }
                }
                Ok(evidence)
            } else {
                Ok(evidence)
            }
        })
    }
    /// Explicit host cleanup, not a controller resume/reattach or detached daemon.
    pub async fn close(&self) -> Result<Vec<OperationKey>> {
        self.0
            .closing
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "Pi records unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut uncertain = Vec::new();
        // Include unresolved scope evidence even after a pipe was removed or an
        // ambiguous spawn never yielded one. Repeated close cannot erase it.
        for record in records {
            if matches!(record.stage, OperationStage::Completed { .. }) {
                continue;
            }
            if !matches!(
                self.control(
                    ExecutionControl {
                        key: record.binding.key().clone(),
                        epoch: record.binding.epoch()
                    },
                    true
                )
                .await,
                Ok(Evidence::Suspended | Evidence::Completed(_) | Evidence::NeverStarted)
            ) {
                uncertain.push(record.binding.key().clone());
                if let Some(scope) = record.scope {
                    let _ = tokio::join!(
                        tokio::time::timeout(
                            self.0.options.setup,
                            self.0.scope.close_admission(scope.clone())
                        ),
                        tokio::time::timeout(self.0.options.setup, self.0.scope.stop(scope))
                    );
                }
            }
        }
        let keys = self
            .0
            .peers
            .lock()
            .map_err(|_| "Pi peers unavailable")?
            .iter()
            .map(|(key, peer)| (key.clone(), peer.peer.scope().clone()))
            .collect::<Vec<_>>();
        let mut jobs = Vec::new();
        for (key, scope) in keys {
            self.retire(&key, &scope).await?;
            let mut peers = self.0.peers.lock().map_err(|_| "Pi peers unavailable")?;
            if let Some(peer) = peers.remove(&key) {
                if peer.peer.exit().is_none() && !uncertain.contains(&key) {
                    uncertain.push(key.clone());
                }
                if let Some(job) = peer.monitor {
                    job.abort();
                    jobs.push(job);
                }
            }
        }
        for job in jobs {
            let _ = job.await;
        }
        let records = self
            .0
            .records
            .lock()
            .map_err(|_| "Pi records unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for record in records {
            if record.launch.profile == super::profile::OAUTH_LOW_PROFILE
                && record
                    .pi_session
                    .as_ref()
                    .is_some_and(|session| session.witness.is_some())
                && sessions::scrub_access(
                    record.clone(),
                    self.0.auth_writes.clone().lock_owned().await,
                )
                .await
                .is_err()
                && !uncertain.contains(record.binding.key())
            {
                uncertain.push(record.binding.key().clone());
            }
        }
        Ok(uncertain)
    }
}
impl LiveDriver for PiDriver {
    fn bind_prepared(&self, record: OperationRecord) -> Result<()> {
        if record.launch.adapter != "pi"
            || record.binding.key().run != self.0.preparation.header().run
        {
            return Err("foreign prepared Pi operation".into());
        }
        if !matches!(record.stage, OperationStage::Completed { .. }) {
            self.0.coordinator.remember(record.clone())?;
        }
        let mut records = self
            .0
            .records
            .lock()
            .map_err(|_| "Pi records unavailable")?;
        if let Some(old) = records.get(record.binding.key()) {
            if !old.binding.same_payload(&record.binding)
                || old.binding.epoch() > record.binding.epoch()
                || old.revision > record.revision
            {
                return Err("Pi prepared binding regressed".into());
            }
        } else if records.len() >= self.0.options.records {
            return Err("Pi record retention exhausted".into());
        }
        records.insert(record.binding.key().clone(), record);
        Ok(())
    }
}
impl ExecutionPort for PiDriver {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.invoke(request, events, false)
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.invoke(request, events, true)
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.control(control, false)
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.control(control, true)
    }
}
