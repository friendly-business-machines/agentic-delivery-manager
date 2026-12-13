//! Bounded ownership around a conformant execution port. Client-future cancellation
//! does not cancel backend work or establish quiescence. This broker is NOT live
//! preflight, a scope provider, a launcher, or a substitute for durable evidence.
//!
//! Store release and backend quiescence are distinct shutdown results. Attempt
//! every cleanup even if the runner failed; do not return early at the first error.
//! This embedding pattern compiles without constructing or prompting a harness:
//! ```no_run
//! use agentic_delivery_manager::{adapters::service::ServiceOwner,
//!     run_store::CloseObserver, runner::{Handle,records::Result}};
//! use tokio::task::JoinHandle;
//! async fn stop_layers(controller:Handle,runner:JoinHandle<Result<()>>,
//!     local_release:CloseObserver,service:ServiceOwner)->Result<()> {
//!     let checkpoint=controller.shutdown().await;
//!     let runner_result=runner.await;
//!     let service_result=service.close().await;
//!     let store_result=local_release.wait().await; // NOT backend proof
//!     let report=service_result?;
//!     store_result?;
//!     if !report.uncertain.is_empty() {
//!         return Err("backend quiescence unconfirmed; retain operation evidence".into());
//!     }
//!     runner_result.map_err(|error|error.to_string())??;
//!     checkpoint?;
//!     Ok(())
//! }
//! ```
//! `ServiceOwner::close` reports the wrapped port's evidence, not independent host
//! certification. Drop remaining native clients/journal owners only after reporting
//! unresolved work; dropping this owner without awaiting close is best effort.
use crate::runner::{ports::*, records::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch},
    task::AbortHandle,
};

#[derive(Debug, Clone)]
pub struct ServiceOptions {
    pub max_operations: usize,
    /// Conservative session registrations, including idle reusable sessions.
    /// No session is evicted without a backend-specific lifecycle decision.
    pub max_sessions: usize,
    pub max_calls: usize,
    pub control_calls: usize,
    pub max_relays: usize,
    pub max_records: usize,
    pub shutdown_grace: Duration,
}
impl Default for ServiceOptions {
    fn default() -> Self {
        Self {
            max_operations: 32,
            max_sessions: 128,
            max_calls: 128,
            control_calls: 33,
            max_relays: 128,
            max_records: 100_000,
            shutdown_grace: Duration::from_secs(30),
        }
    }
}
impl ServiceOptions {
    fn validate(&self) -> Result<()> {
        if [
            self.max_operations,
            self.max_sessions,
            self.max_calls,
            self.control_calls,
            self.max_relays,
            self.max_records,
        ]
        .into_iter()
        .any(|n| n == 0 || n > Semaphore::MAX_PERMITS)
            || self.max_records < self.max_operations
            || self.shutdown_grace.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.shutdown_grace)
                .is_none()
        {
            return Err("invalid owned-service resource bounds".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    pub uncertain: Vec<OperationKey>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceStats {
    pub known_operations: usize,
    pub known_sessions: usize,
    pub active_operations: usize,
    pub owned_jobs: usize,
    pub closing: bool,
}
#[derive(Clone)]
pub struct ServicePort(Arc<Inner>);
pub struct ServiceOwner(Option<Arc<Inner>>);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Start,
    Reattach,
    Inspect,
    Stop,
    Relay,
}
struct Operation {
    epoch: u64,
    visit: Option<VisitId>,
    generation: u64,
    stop_sequence: u64,
    admission_sequence: u64,
    stopping: bool,
    issued: bool,
    quiescent: bool,
    never_started: bool,
    start_jobs: usize,
    slot: Option<OwnedSemaphorePermit>,
}
struct BoundControl {
    control: ExecutionControl,
    generation: u64,
    invocation: ControlFuture,
}
struct State {
    epochs: BTreeMap<RunId, u64>,
    operations: BTreeMap<OperationKey, Operation>,
    sessions: BTreeSet<(RunId, SessionId)>,
    jobs: BTreeMap<u64, AbortHandle>,
}
struct Inner {
    backend: Arc<dyn ExecutionPort>,
    options: ServiceOptions,
    operations: Arc<Semaphore>,
    normal: Arc<Semaphore>,
    control: Arc<Semaphore>,
    relays: Arc<Semaphore>,
    state: Mutex<State>,
    sequence: AtomicU64,
    job_sequence: AtomicU64,
    closing: AtomicBool,
    changed: watch::Sender<u64>,
}
impl Inner {
    fn next(counter: &AtomicU64) -> Result<u64> {
        counter
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1))
            .map_err(|_| "service identity space exhausted".into())
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| "owned-service state poisoned".into())
    }
    fn enter(
        &self,
        key: &OperationKey,
        request: Option<&DispatchRequest>,
        purpose: Purpose,
        sequence: u64,
        control: Option<&ExecutionControl>,
    ) -> Result<u64> {
        if self.closing.load(Ordering::SeqCst) && purpose != Purpose::Stop {
            return Err("owned service is closing".into());
        }
        let mut state = self.lock()?;
        let epoch = request
            .map(|request| request.epoch)
            .or_else(|| control.map(|control| control.epoch))
            .ok_or("service call lacks controller ownership")?;
        if epoch == 0
            || state
                .epochs
                .get(&key.run)
                .is_some_and(|current| *current > epoch)
        {
            return Err("stale owned-service controller epoch".into());
        }
        let session = request.and_then(|request| match &request.kind {
            RequestKind::Agent { session, .. } => Some((request.key.run.clone(), session.clone())),
            _ => None,
        });
        if let Some(session) = &session
            && !state.sessions.contains(session)
            && state.sessions.len() >= self.options.max_sessions
        {
            return Err("owned-service session capacity exhausted; no implicit eviction".into());
        }
        if !state.operations.contains_key(key) {
            if state.operations.len() >= self.options.max_records {
                return Err("owned-service identity retention exhausted".into());
            }
            state.operations.insert(
                key.clone(),
                Operation {
                    epoch: 0,
                    visit: None,
                    generation: 0,
                    stop_sequence: 0,
                    admission_sequence: 0,
                    stopping: false,
                    issued: false,
                    quiescent: false,
                    never_started: false,
                    start_jobs: 0,
                    slot: None,
                },
            );
        }
        let op = state.operations.get_mut(key).unwrap();
        if control.is_some() && (epoch < op.epoch || sequence < op.admission_sequence) {
            return Err("service control superseded before backend binding".into());
        }
        if let Some(request) = request {
            if request.epoch < op.epoch || op.visit.as_ref().is_some_and(|v| v != &request.visit) {
                return Err("stale service epoch or changed visit".into());
            }
            if sequence <= op.stop_sequence
                || (purpose == Purpose::Start && op.issued && !op.never_started)
            {
                return Err(
                    "operation already admitted or superseded; inspect instead of retrying".into(),
                );
            }
            op.visit = Some(request.visit.clone());
        }
        op.epoch = epoch;
        if op.slot.is_none() && !op.quiescent {
            op.slot = Some(
                self.operations
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| "owned-service execution capacity exhausted")?,
            );
        }
        match purpose {
            Purpose::Start | Purpose::Reattach => {
                if op.slot.is_none() {
                    op.slot = Some(
                        self.operations
                            .clone()
                            .try_acquire_owned()
                            .map_err(|_| "owned-service execution capacity exhausted")?,
                    );
                }
                op.generation = op
                    .generation
                    .checked_add(1)
                    .ok_or("service generation exhausted")?;
                op.admission_sequence = sequence;
                op.stopping = false;
                op.issued = true;
                op.quiescent = false;
                op.never_started = false;
                op.start_jobs += 1;
            }
            Purpose::Stop => {
                if !op.stopping {
                    op.generation = op
                        .generation
                        .checked_add(1)
                        .ok_or("service generation exhausted")?;
                }
                op.stopping = true;
                op.stop_sequence = op.stop_sequence.max(sequence);
            }
            _ => {}
        }
        let generation = op.generation;
        state.epochs.insert(key.run.clone(), epoch);
        if let Some(session) = session {
            state.sessions.insert(session);
        }
        Ok(generation)
    }
    fn finish(
        &self,
        key: &OperationKey,
        generation: u64,
        purpose: Purpose,
        result: Result<Evidence>,
    ) -> Result<Evidence> {
        let mut state = self.lock()?;
        let op = state
            .operations
            .get_mut(key)
            .ok_or("service operation disappeared")?;
        if matches!(purpose, Purpose::Start | Purpose::Reattach) {
            op.start_jobs = op.start_jobs.saturating_sub(1);
        }
        if generation != op.generation {
            if op.quiescent && op.start_jobs == 0 {
                op.slot.take();
            }
            return Err("service request superseded by stop or reattachment".into());
        }
        if op.stopping
            && op.quiescent
            && matches!(result, Ok(Evidence::Running | Evidence::Unknown(_)))
        {
            return Err("active inspection superseded by confirmed stop".into());
        }
        match &result {
            Ok(Evidence::NeverStarted) => {
                op.quiescent = true;
                op.never_started = true;
            }
            Ok(Evidence::Suspended | Evidence::Completed(_)) => {
                op.quiescent = true;
                op.never_started = false;
            }
            // This service owns native agent/command operations, not typed issue
            // evidence. Such a reply cannot establish its scope's quiescence.
            Ok(Evidence::Running | Evidence::Unknown(_) | Evidence::IssueCompleted { .. })
            | Err(_) => op.quiescent = false,
        }
        if op.quiescent && op.start_jobs == 0 {
            op.slot.take();
        }
        result
    }
    fn receipt_seen(&self, key: &OperationKey, generation: u64) {
        if let Ok(mut state) = self.lock()
            && let Some(op) = state.operations.get_mut(key)
            && op.generation == generation
        {
            op.quiescent = true;
            op.never_started = false;
            if op.start_jobs == 0 {
                op.slot.take();
            }
        }
    }
    fn spawn_job<F, T>(
        self: &Arc<Self>,
        key: OperationKey,
        purpose: Purpose,
        generation: u64,
        future: F,
    ) -> Result<oneshot::Receiver<T>>
    where
        F: std::future::Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let id = Self::next(&self.job_sequence)?;
        let (reply, receive) = oneshot::channel();
        let (go, begin) = oneshot::channel();
        let lease = JobLease {
            inner: self.clone(),
            key,
            purpose,
            generation,
            id,
            finished: false,
        };
        let task = tokio::spawn(async move {
            if begin.await.is_err() {
                return;
            }
            let result = future.await;
            let _ = reply.send(result);
            // Consume the WHOLE guard so precise async field capture cannot drop
            // the ownership record before the backend future has completed.
            lease.complete();
        });
        self.lock()?.jobs.insert(id, task.abort_handle());
        let _ = go.send(());
        Ok(receive)
    }
    async fn relay(
        self: Arc<Self>,
        mut input: mpsc::Receiver<Delivery>,
        events: mpsc::Sender<Delivery>,
        request: DispatchRequest,
        generation: u64,
        _permit: OwnedSemaphorePermit,
    ) {
        while let Some(delivery) = input.recv().await {
            if delivery.observation.key != request.key
                || delivery.observation.visit != request.visit
                || delivery.observation.epoch != request.epoch
            {
                let _ = delivery.acknowledgement.send(Err(
                    "foreign operation delivery rejected by owned service".into(),
                ));
                continue;
            }
            // Completion is a native lifecycle fact; acknowledgement is a separate
            // durability fact and must still travel back to the original backend.
            self.receipt_seen(&request.key, generation);
            let (acknowledgement, response) = oneshot::channel();
            if events
                .send(Delivery {
                    observation: delivery.observation,
                    acknowledgement,
                })
                .await
                .is_err()
            {
                let _ = delivery
                    .acknowledgement
                    .send(Err("controller disconnected; retain completion".into()));
                break;
            }
            let result = response.await.unwrap_or_else(|_| {
                Err("controller acknowledgement lost; retain completion".into())
            });
            let _ = delivery.acknowledgement.send(result);
            break;
        }
    }
    fn bind_control(
        &self,
        control: ExecutionControl,
        purpose: Purpose,
        sequence: u64,
    ) -> Result<BoundControl> {
        control.validate()?;
        let generation = self.enter(&control.key, None, purpose, sequence, Some(&control))?;
        let state = self.lock()?;
        let current = state
            .operations
            .get(&control.key)
            .ok_or("service operation disappeared")?;
        if current.generation != generation
            || current.epoch != control.epoch
            || state.epochs.get(&control.key.run) != Some(&control.epoch)
        {
            return Err("service control superseded before backend binding".into());
        }
        let invocation = match purpose {
            Purpose::Inspect => self.backend.inspect(control.clone()),
            Purpose::Stop => self.backend.suspend(control.clone()),
            _ => return Err("invalid bound control purpose".into()),
        };
        Ok(BoundControl {
            control,
            generation,
            invocation,
        })
    }
    async fn call(
        self: Arc<Self>,
        request: Option<DispatchRequest>,
        key: OperationKey,
        events: Option<mpsc::Sender<Delivery>>,
        purpose: Purpose,
        sequence: u64,
        bound: Option<BoundControl>,
    ) -> Result<Evidence> {
        let calls = if purpose == Purpose::Stop {
            &self.control
        } else {
            &self.normal
        };
        let permit = calls
            .clone()
            .try_acquire_owned()
            .map_err(|_| "owned-service call capacity exhausted")?;
        let relay_permit = if events.is_some() {
            Some(
                self.relays
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| "owned-service relay capacity exhausted")?,
            )
        } else {
            None
        };
        let generation = if let Some(bound) = &bound {
            bound.generation
        } else {
            self.enter(&key, request.as_ref(), purpose, sequence, None)?
        };
        let backend = self.backend.clone();
        let owner = self.clone();
        let job_key = key.clone();
        let future = async move {
            let _permit = permit;
            if matches!(purpose, Purpose::Start | Purpose::Reattach) {
                let allowed = owner.lock().is_ok_and(|state| {
                    state
                        .operations
                        .get(&job_key)
                        .is_some_and(|op| op.generation == generation && !op.stopping)
                }) && !owner.closing.load(Ordering::SeqCst);
                if !allowed {
                    return owner.finish(
                        &job_key,
                        generation,
                        purpose,
                        Err("admission superseded before backend invocation".into()),
                    );
                }
            }
            let result = match purpose {
                Purpose::Start | Purpose::Reattach => {
                    let request = request.unwrap();
                    let (source, input) = mpsc::channel(1);
                    let relay_owner = owner.clone();
                    let relay_request = request.clone();
                    let relay = async move {
                        relay_owner
                            .relay(
                                input,
                                events.unwrap(),
                                relay_request,
                                generation,
                                relay_permit.unwrap(),
                            )
                            .await;
                    };
                    // The relay is owned independently of the start/reattach client.
                    let spawned =
                        owner.spawn_job(job_key.clone(), Purpose::Relay, generation, relay);
                    if let Err(error) = spawned {
                        Err(error)
                    } else {
                        // Construct the port future under the same ownership lock
                        // as this final authorization. A conforming live backend
                        // captures its admission ticket synchronously here, so a
                        // stop cannot win between the check and ticket capture.
                        // Port constructors must be nonblocking/non-reentrant.
                        let invocation = owner.lock().map(|state| {
                            let allowed = state
                                .operations
                                .get(&job_key)
                                .is_some_and(|op| op.generation == generation && !op.stopping)
                                && !owner.closing.load(Ordering::SeqCst);
                            if !allowed {
                                None
                            } else if purpose == Purpose::Start {
                                Some(backend.start(request, source))
                            } else {
                                Some(backend.reattach(request, source))
                            }
                        });
                        match invocation {
                            Ok(Some(future)) => future.await,
                            Ok(None) => Err("admission superseded before ticket capture".into()),
                            Err(error) => Err(error),
                        }
                    }
                }
                Purpose::Inspect | Purpose::Stop => {
                    let bound = bound.ok_or("service control was not bound at construction")?;
                    let allowed = owner.lock().is_ok_and(|state| {
                        state.epochs.get(&job_key.run) == Some(&bound.control.epoch)
                            && state.operations.get(&job_key).is_some_and(|op| {
                                op.generation == generation && op.epoch == bound.control.epoch
                            })
                    });
                    if !allowed {
                        Err("service control superseded before backend effects".into())
                    } else {
                        bound.invocation.await
                    }
                }
                Purpose::Relay => unreachable!(),
            };
            owner.finish(&job_key, generation, purpose, result)
        };
        let receive = self.spawn_job(key, purpose, generation, future)?;
        receive.await.map_err(|_| {
            "owned service call ended without evidence; reconcile operation".to_owned()
        })?
    }
}
struct JobLease {
    inner: Arc<Inner>,
    key: OperationKey,
    purpose: Purpose,
    generation: u64,
    id: u64,
    finished: bool,
}
impl JobLease {
    fn complete(mut self) {
        self.finished = true;
    }
}
impl Drop for JobLease {
    fn drop(&mut self) {
        if !self.finished && matches!(self.purpose, Purpose::Start | Purpose::Reattach) {
            let _ = self.inner.finish(
                &self.key,
                self.generation,
                self.purpose,
                Err("owned backend call cancelled; native state is uncertain".into()),
            );
        }
        if let Ok(mut state) = self.inner.lock() {
            state.jobs.remove(&self.id);
        }
        self.inner.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
}
impl ServicePort {
    pub fn stats(&self) -> Result<ServiceStats> {
        let state = self.0.lock()?;
        Ok(ServiceStats {
            known_operations: state.operations.len(),
            known_sessions: state.sessions.len(),
            active_operations: state
                .operations
                .values()
                .filter(|op| op.slot.is_some())
                .count(),
            owned_jobs: state.jobs.len(),
            closing: self.0.closing.load(Ordering::SeqCst),
        })
    }
    /// Wrap an explicitly supplied, trusted port. This does not certify that port
    /// for live execution; whole-workflow preflight and scope proof are separate.
    pub fn spawn(
        backend: Arc<dyn ExecutionPort>,
        options: ServiceOptions,
    ) -> Result<(Self, ServiceOwner)> {
        tokio::runtime::Handle::try_current()
            .map_err(|_| "owned service requires a Tokio runtime")?;
        options.validate()?;
        let inner = Arc::new(Inner {
            backend,
            operations: Arc::new(Semaphore::new(options.max_operations)),
            normal: Arc::new(Semaphore::new(options.max_calls)),
            control: Arc::new(Semaphore::new(options.control_calls)),
            relays: Arc::new(Semaphore::new(options.max_relays)),
            options,
            state: Mutex::new(State {
                epochs: BTreeMap::new(),
                operations: BTreeMap::new(),
                sessions: BTreeSet::new(),
                jobs: BTreeMap::new(),
            }),
            sequence: AtomicU64::new(1),
            job_sequence: AtomicU64::new(1),
            closing: AtomicBool::new(false),
            changed: watch::channel(0).0,
        });
        Ok((Self(inner.clone()), ServiceOwner(Some(inner))))
    }
    fn submit(
        &self,
        request: Option<DispatchRequest>,
        key: OperationKey,
        events: Option<mpsc::Sender<Delivery>>,
        purpose: Purpose,
    ) -> PortFuture<'_, Evidence> {
        let inner = self.0.clone();
        let sequence = Inner::next(&inner.sequence);
        Box::pin(async move {
            inner
                .call(request, key, events, purpose, sequence?, None)
                .await
        })
    }
}
impl ServicePort {
    fn submit_control(&self, control: ExecutionControl, purpose: Purpose) -> ControlFuture {
        let inner = self.0.clone();
        let key = control.key.clone();
        let sequence = Inner::next(&inner.sequence);
        let bound = sequence.and_then(|sequence| {
            inner
                .bind_control(control, purpose, sequence)
                .map(|bound| (sequence, bound))
        });
        Box::pin(async move {
            let (sequence, bound) = bound?;
            inner
                .call(None, key, None, purpose, sequence, Some(bound))
                .await
        })
    }
}
impl ExecutionPort for ServicePort {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.submit(
            Some(request.clone()),
            request.key,
            Some(events),
            Purpose::Start,
        )
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.submit_control(control, Purpose::Inspect)
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.submit(
            Some(request.clone()),
            request.key,
            Some(events),
            Purpose::Reattach,
        )
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.submit_control(control, Purpose::Stop)
    }
}
impl ServiceOwner {
    /// Wait at most the original shutdown grace. The report explicitly lists work
    /// lacking quiescence proof; closing this owner is never a durable-pause ack.
    pub async fn close(mut self) -> Result<ShutdownReport> {
        close_inner(self.0.take().unwrap()).await
    }
}
impl Drop for ServiceOwner {
    fn drop(&mut self) {
        if let Some(inner) = self.0.take() {
            inner.closing.store(true, Ordering::SeqCst);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    let _ = close_inner(inner).await;
                });
            }
        }
    }
}
async fn close_inner(inner: Arc<Inner>) -> Result<ShutdownReport> {
    inner.closing.store(true, Ordering::SeqCst);
    let deadline = tokio::time::Instant::now() + inner.options.shutdown_grace;
    let keys: Vec<_> = {
        let state = inner.lock()?;
        state
            .operations
            .iter()
            .filter(|(_, op)| !op.quiescent)
            .map(|(key, op)| ExecutionControl {
                key: key.clone(),
                epoch: state.epochs.get(&key.run).copied().unwrap_or(op.epoch),
            })
            .collect()
    };
    let mut stops = tokio::task::JoinSet::new();
    for control in keys {
        let owner = inner.clone();
        let bound = Inner::next(&owner.sequence).and_then(|sequence| {
            owner
                .bind_control(control, Purpose::Stop, sequence)
                .map(|bound| (sequence, bound))
        });
        stops.spawn(async move {
            let (sequence, bound) = bound?;
            let key = bound.control.key.clone();
            owner
                .call(None, key, None, Purpose::Stop, sequence, Some(bound))
                .await
        });
    }
    let _ = tokio::time::timeout_at(deadline, async {
        while stops.join_next().await.is_some() {}
    })
    .await;
    let all_settled = {
        let state = inner.lock()?;
        state.operations.values().all(|op| op.quiescent)
    };
    if all_settled {
        let abort = { inner.lock()?.jobs.values().cloned().collect::<Vec<_>>() };
        for task in abort {
            task.abort();
        }
    }
    let mut changed = inner.changed.subscribe();
    let _ = tokio::time::timeout_at(deadline, async {
        loop {
            if inner.lock().is_ok_and(|s| s.jobs.is_empty()) {
                break;
            }
            if changed.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let (uncertain, abort) = {
        let state = inner.lock()?;
        (
            state
                .operations
                .iter()
                .filter(|(_, op)| !op.quiescent)
                .map(|(key, _)| key.clone())
                .collect(),
            state.jobs.values().cloned().collect::<Vec<_>>(),
        )
    };
    for task in abort {
        task.abort();
    }
    Ok(ShutdownReport { uncertain })
}
