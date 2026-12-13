//! Joint native/scope evidence and an independent stopping path. Scope declarations
//! are trusted embedding boundaries; neither cached Running nor PID existence is
//! promoted to quiescence. No process is spawned by this coordinator.
use super::{
    contracts::OperationBinding,
    journal::AdapterJournal,
    ledger::{NativeBinding, OperationRecord, OperationStage},
    receipts::{CompletionProof, NativeTerminal},
    scope::*,
};
use crate::runner::{ports::*, records::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeState {
    Active,
    Idle {
        continuable: bool,
    },
    NeverStarted,
    Completed {
        completion: Completion,
        terminal: NativeTerminal,
    },
    Unknown {
        reason: String,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCheckpoint {
    pub binding: OperationBinding,
    pub native: Option<NativeBinding>,
    pub state: NativeState,
}
impl NativeCheckpoint {
    pub fn verify(&self, record: &OperationRecord) -> Result<()> {
        if !self.binding.same_payload(&record.binding) || self.native != record.native {
            return Err(
                "native operation/session/process identity does not match the bound generation"
                    .into(),
            );
        }
        if let Some(native) = &self.native {
            native.verify(&record.binding)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopProof {
    pub scope: ScopeObservation,
    pub native: NativeCheckpoint,
}
impl StopProof {
    pub fn disposition(&self, record: &OperationRecord) -> Result<Option<bool>> {
        self.native.verify(record)?;
        self.scope.scope.verify(&record.binding)?;
        if record.scope.as_ref() != Some(&self.scope.scope) {
            return Err("stop observation belongs to another scope instance".into());
        }
        self.validate_identity(&record.binding)
    }
    pub fn validate_identity(&self, binding: &OperationBinding) -> Result<Option<bool>> {
        if !self.native.binding.same_payload(binding) {
            return Err("stop proof names another operation payload".into());
        }
        self.scope.scope.verify(binding)?;
        if let Some(native) = &self.native.native {
            native.verify(binding)?;
            if native.scope != self.scope.scope {
                return Err("native stop scope changed".into());
            }
        }
        match (&self.scope.state, &self.native.state) {
            (ScopeState::NeverAdmitted, NativeState::NeverStarted)
                if self.native.native.is_none() =>
            {
                Ok(None)
            }
            (
                ScopeState::Quiescent { continuable: scope },
                NativeState::Idle {
                    continuable: native,
                },
            ) if self.native.native.is_some() => Ok(Some(*scope && *native)),
            _ => Err(
                "native and scope evidence do not establish quiescence or never-admitted work"
                    .into(),
            ),
        }
    }
}
/// Constructors must be nonblocking/non-reentrant and bind the supplied native
/// record before returning; deferred work must never resolve a newer generation
/// by operation key. Cancellation closes that original generation synchronously.
pub trait NativeControl: Send + Sync {
    /// Fresh inspection for this exact record; must not prompt, resume or guess a
    /// task/session. Client cancellation is not backend suspension.
    fn inspect(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint>;
    /// Independent of any stalled inspector. Close future native admission, cancel
    /// queued/active work and all outstanding controls, then return an attributable
    /// post-cancellation checkpoint. A pending abort/control is not idle proof.
    fn cancel(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint>;
}
#[derive(Clone)]
pub struct AdmissionFence(Arc<AtomicU8>);
impl AdmissionFence {
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::SeqCst) & 1 != 0 {
            Err("operation admission is closed".into())
        } else {
            Ok(())
        }
    }
    /// Atomically enter the single native spawn after durable admission and before
    /// calling the scope provider. A check followed by a spawn is not sufficient.
    pub fn enter(&self) -> Result<()> {
        self.0
            .compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| "operation admission closed or already entered".into())
    }
    fn close(&self) -> bool {
        self.0.fetch_or(1, Ordering::SeqCst) & 2 != 0
    }
    fn claim_terminal(&self) -> Result<()> {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |state| {
                if state & 1 != 0 {
                    None
                } else {
                    Some(state | 4)
                }
            })
            .map(|_| ())
            .map_err(|_| "stop/suspension preceded whole-operation completion proof".into())
    }
}
#[derive(Clone)]
struct BoundScopeControl {
    control: ExecutionControl,
    binding: OperationBinding,
    fence: AdmissionFence,
    scope: Option<ScopeReference>,
}
#[derive(Clone)]
pub struct ScopedControl {
    owner: ScopeCoordinator,
    bound: BoundScopeControl,
}
impl ScopedControl {
    pub fn check(&self) -> Result<()> {
        self.owner.check_bound(&self.bound)
    }
    pub fn stop(&self) -> ControlFuture {
        let checked = (|| {
            let cache = self
                .owner
                .cache
                .lock()
                .map_err(|_| "scope cache unavailable")?;
            self.owner.check_locked(&cache, &self.bound)?;
            self.bound.fence.close();
            Ok::<_, String>(())
        })();
        let owner = self.owner.clone();
        let bound = self.bound.clone();
        Box::pin(async move {
            checked?;
            owner.stop_bound(bound).await
        })
    }
    pub fn inspect(&self) -> ControlFuture {
        let owner = self.owner.clone();
        let bound = self.bound.clone();
        Box::pin(async move { owner.inspect_bound(bound).await })
    }
    pub async fn record(&self) -> Result<Option<OperationRecord>> {
        self.owner.record(&self.bound).await
    }
    pub async fn admission_record(&self) -> Result<Option<OperationRecord>> {
        self.owner.read_record(&self.bound, false).await
    }
    pub fn retained_scope(&self) -> Result<Option<ScopeReference>> {
        let cache = self
            .owner
            .cache
            .lock()
            .map_err(|_| "scope cache unavailable")?;
        self.owner.check_locked(&cache, &self.bound)?;
        Ok(cache
            .get(&self.bound.control.key)
            .and_then(|cached| cached.record.scope.clone()))
    }
}
struct Cached {
    generation_scope: Option<ScopeReference>,
    record: OperationRecord,
    fence: AdmissionFence,
    // Both terminal halves were confirmed before stop won the fence. Retain
    // that fact across failed/lost journal acknowledgements and canceled clients.
    terminal: Option<(Completion, CompletionProof)>,
}
#[derive(Clone)]
pub struct ScopeCoordinator {
    journal: Arc<AdapterJournal>,
    scope: Arc<dyn ExecutionScope>,
    native: Arc<dyn NativeControl>,
    host: Arc<str>,
    deadline: Duration,
    capacity: usize,
    cache: Arc<Mutex<BTreeMap<OperationKey, Cached>>>,
    tickets: Arc<Mutex<BTreeMap<OperationKey, (OperationBinding, AdmissionFence)>>>,
}
impl ScopeCoordinator {
    pub fn new(
        journal: Arc<AdapterJournal>,
        scope: Option<Arc<dyn ExecutionScope>>,
        native: Arc<dyn NativeControl>,
        host: String,
        deadline: Duration,
        capacity: usize,
    ) -> Result<Self> {
        let scope = scope.ok_or("execution-scope provider required")?;
        if host.trim().is_empty()
            || deadline.is_zero()
            || tokio::time::Instant::now().checked_add(deadline).is_none()
            || capacity == 0
        {
            return Err("invalid scope coordination bounds".into());
        }
        Ok(Self {
            journal,
            scope,
            native,
            host: host.into(),
            deadline,
            capacity,
            cache: Arc::new(Mutex::new(BTreeMap::new())),
            tickets: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }
    /// Capture synchronously in the native port's start method, BEFORE returning
    /// its future. Only an authorized new start of an unstarted intent may reserve
    /// a fresh ticket; old futures keep their permanently closed ticket.
    pub fn reserve_admission(&self, binding: OperationBinding) -> Result<AdmissionFence> {
        self.reserve(binding, None)
    }
    pub fn reserve_continuation(&self, record: &OperationRecord) -> Result<AdmissionFence> {
        self.continuation_candidate(record)?;
        self.reserve(record.binding.clone(), Some(record))
    }
    fn reserve(
        &self,
        binding: OperationBinding,
        continuation: Option<&OperationRecord>,
    ) -> Result<AdmissionFence> {
        if !binding.same_payload(&binding) || binding.epoch() != self.journal.controller_epoch() {
            return Err("invalid or superseded admission binding".into());
        }
        let mut cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        if let Some(record) = continuation
            && !cache.get(binding.key()).is_some_and(|cached| {
                cached.record.revision == record.revision && cached.record.binding == record.binding
            })
        {
            return Err("continuation cache/epoch changed before reservation".into());
        }
        if cache.get(binding.key()).is_some_and(|c| {
            continuation.is_none()
                && !matches!(
                    c.record.stage,
                    OperationStage::Prepared | OperationStage::ProvenUnstarted
                )
        }) {
            return Err("existing admitted work requires inspection, not a new start".into());
        }
        let mut tickets = self
            .tickets
            .lock()
            .map_err(|_| "admission tickets unavailable")?;
        if let Some((old, fence)) = tickets.get(binding.key()) {
            if !old.same_payload(&binding) || old.epoch() > binding.epoch() {
                return Err("admission payload changed or epoch regressed".into());
            }
            fence.close();
        } else if tickets.len() >= self.capacity {
            return Err("admission ticket capacity exhausted".into());
        }
        let fence = AdmissionFence(Arc::new(AtomicU8::new(0)));
        if let Some(cached) = cache.get_mut(binding.key()) {
            cached.fence = fence.clone();
            cached.generation_scope = None;
        }
        tickets.insert(binding.key().clone(), (binding, fence.clone()));
        Ok(fence)
    }
    /// Synchronous stop-side counterpart, including reservations whose journal
    /// preparation is still pending. This does not itself prove quiescence.
    pub fn fence_admission(&self, control: ExecutionControl) -> Result<()> {
        self.capture_control(control.key, control.epoch, true, true)
            .map(|_| ())
    }
    /// Keep stop authority outside a controller future before awaiting native I/O.
    /// Replacing immutable data or reopening a closed fence is not permitted here.
    pub fn remember(&self, record: OperationRecord) -> Result<AdmissionFence> {
        self.remember_inner(record, None)
    }
    fn remember_inner(
        &self,
        record: OperationRecord,
        bound: Option<&BoundScopeControl>,
    ) -> Result<AdmissionFence> {
        if record.binding.epoch() != self.journal.controller_epoch() {
            return Err("scope record belongs to a superseded writer epoch".into());
        }
        self.scope
            .profile()
            .require(&record.launch.scope_profile, &self.host)?;
        if let Some(scope) = &record.scope {
            scope.verify(&record.binding)?;
        }
        if let Some(native) = &record.native {
            native.verify(&record.binding)?;
        }
        let mut cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        if let Some(bound) = bound {
            self.check_locked(&cache, bound)?;
        }
        if let Some(old) = cache.get_mut(record.binding.key()) {
            if old
                .generation_scope
                .as_ref()
                .is_some_and(|scope| Some(scope) != record.scope.as_ref())
            {
                return Err("scope generation changed without fresh admission".into());
            }
            if !old.record.binding.same_payload(&record.binding)
                || old.record.launch != record.launch
                || record.binding.epoch() < old.record.binding.epoch()
                || record.revision < old.record.revision
            {
                return Err("scope binding changed or epoch regressed".into());
            }
            if matches!(
                record.stage,
                OperationStage::Quiescent { .. }
                    | OperationStage::ProvenUnstarted
                    | OperationStage::Completed { .. }
            ) {
                old.fence.close();
            }
            old.generation_scope = record.scope.clone();
            old.record = record;
            return Ok(old.fence.clone());
        }
        if cache.len() >= self.capacity {
            return Err("scope cache capacity exhausted".into());
        }
        let closed = matches!(
            record.stage,
            OperationStage::Quiescent { .. }
                | OperationStage::ProvenUnstarted
                | OperationStage::Completed { .. }
        );
        let fence = {
            let mut tickets = self
                .tickets
                .lock()
                .map_err(|_| "admission tickets unavailable")?;
            if let Some((binding, fence)) = tickets.get(record.binding.key()) {
                if !binding.same_payload(&record.binding)
                    || binding.epoch() > record.binding.epoch()
                {
                    return Err("scope reservation identity conflict".into());
                }
                if closed {
                    fence.close();
                }
                fence.clone()
            } else {
                if tickets.len() >= self.capacity {
                    return Err("admission ticket capacity exhausted".into());
                }
                let entered = record.scope.is_some()
                    && !matches!(record.stage, OperationStage::ProvenUnstarted);
                let fence = AdmissionFence(Arc::new(AtomicU8::new(
                    u8::from(closed) | if entered { 2 } else { 0 },
                )));
                tickets.insert(
                    record.binding.key().clone(),
                    (record.binding.clone(), fence.clone()),
                );
                fence
            }
        };
        cache.insert(
            record.binding.key().clone(),
            Cached {
                generation_scope: record.scope.clone(),
                record,
                fence: fence.clone(),
                terminal: None,
            },
        );
        Ok(fence)
    }
    fn capture_control(
        &self,
        key: OperationKey,
        epoch: u64,
        stop: bool,
        fence_unstarted: bool,
    ) -> Result<BoundScopeControl> {
        let control = ExecutionControl { key, epoch };
        control.validate()?;
        if control.epoch != self.journal.controller_epoch() {
            return Err("stale scope controller epoch".into());
        }
        let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        let (binding, fence, scope, unstarted) = if let Some(cached) = cache.get(&control.key) {
            (
                cached.record.binding.clone(),
                cached.fence.clone(),
                cached.generation_scope.clone(),
                matches!(
                    cached.record.stage,
                    OperationStage::Prepared | OperationStage::ProvenUnstarted
                ),
            )
        } else {
            let tickets = self
                .tickets
                .lock()
                .map_err(|_| "admission tickets unavailable")?;
            let (binding, fence) = tickets.get(&control.key).ok_or(
                "scope control requires a retained native generation or admission reservation",
            )?;
            (binding.clone(), fence.clone(), None, true)
        };
        if binding.epoch() != control.epoch {
            return Err("stale scope controller epoch".into());
        }
        if stop || (unstarted && fence_unstarted) {
            fence.close();
        }
        Ok(BoundScopeControl {
            control,
            binding,
            fence,
            scope,
        })
    }
    fn check_locked(
        &self,
        cache: &BTreeMap<OperationKey, Cached>,
        bound: &BoundScopeControl,
    ) -> Result<()> {
        if bound.control.epoch != self.journal.controller_epoch() {
            return Err("scope control superseded by verified writer epoch".into());
        }
        if let Some(cached) = cache.get(&bound.control.key) {
            if !Arc::ptr_eq(&cached.fence.0, &bound.fence.0)
                || cached.record.binding.epoch() != bound.control.epoch
                || !cached.record.binding.same_payload(&bound.binding)
                || bound
                    .scope
                    .as_ref()
                    .is_some_and(|scope| cached.generation_scope.as_ref() != Some(scope))
            {
                return Err("scope control superseded by ownership or native generation".into());
            }
        } else {
            let tickets = self
                .tickets
                .lock()
                .map_err(|_| "admission tickets unavailable")?;
            if !tickets
                .get(&bound.control.key)
                .is_some_and(|(binding, fence)| {
                    Arc::ptr_eq(&fence.0, &bound.fence.0)
                        && binding.epoch() == bound.control.epoch
                        && binding.same_payload(&bound.binding)
                })
            {
                return Err("scope control lost original admission reservation".into());
            }
        }
        Ok(())
    }
    fn check_bound(&self, bound: &BoundScopeControl) -> Result<()> {
        let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        self.check_locked(&cache, bound)
    }
    async fn record(&self, bound: &BoundScopeControl) -> Result<Option<OperationRecord>> {
        self.read_record(bound, true).await
    }
    async fn read_record(
        &self,
        bound: &BoundScopeControl,
        remember: bool,
    ) -> Result<Option<OperationRecord>> {
        let snapshot = self.journal.snapshot().await?;
        let Some(record) = snapshot
            .operations
            .get(&bound.control.key.operation)
            .filter(|record| record.binding.key() == &bound.control.key)
            .cloned()
        else {
            self.check_bound(bound)?;
            if bound.fence.0.load(Ordering::SeqCst) & 3 == 1 {
                return Ok(None);
            }
            return Err("unknown scoped operation".into());
        };
        if record.binding.epoch() != bound.control.epoch
            || !record.binding.same_payload(&bound.binding)
            || bound
                .scope
                .as_ref()
                .is_some_and(|scope| record.scope.as_ref() != Some(scope))
        {
            return Err("stale scope controller epoch or native generation".into());
        }
        if remember {
            self.remember_inner(record.clone(), Some(bound))?;
        } else {
            self.check_bound(bound)?;
        }
        Ok(Some(record))
    }
    /// Completed operations retain durable journal evidence but need no live stop
    /// cache slot. Suspended/uncertain work cannot be discarded by this method.
    pub fn forget_completed(&self, key: &OperationKey) -> Result<()> {
        let mut cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        if !cache
            .get(key)
            .is_some_and(|c| matches!(c.record.stage, OperationStage::Completed { .. }))
        {
            return Err("only completed scope authority can be released".into());
        }
        cache.remove(key);
        self.tickets
            .lock()
            .map_err(|_| "admission tickets unavailable")?
            .remove(key);
        Ok(())
    }
    pub fn continuation_candidate(&self, record: &OperationRecord) -> Result<()> {
        if !matches!(
            record.stage,
            OperationStage::Quiescent { continuable: true }
        ) {
            return Err("operation is not proven continuable; do not replay it".into());
        }
        if record
            .stop_proof
            .as_ref()
            .ok_or("continuation lacks stop proof")?
            .disposition(record)?
            != Some(true)
        {
            return Err("continuation lacks joint resumability proof".into());
        }
        Ok(())
    }
    pub fn track_generation(&self, control: ExecutionControl) -> Result<ScopedControl> {
        Ok(ScopedControl {
            owner: self.clone(),
            bound: self.capture_control(control.key, control.epoch, false, false)?,
        })
    }
    pub fn inspect(&self, key: OperationKey, epoch: u64) -> ControlFuture {
        let bound = self.capture_control(key, epoch, false, true);
        let owner = self.clone();
        Box::pin(async move { owner.inspect_bound(bound?).await })
    }
    async fn inspect_bound(&self, bound: BoundScopeControl) -> Result<Evidence> {
        let Some(record) = self.record(&bound).await? else {
            return Ok(Evidence::NeverStarted);
        };
        let key = bound.control.key.clone();
        if matches!(record.stage, OperationStage::Completed { .. }) {
            return Ok(record.evidence());
        }
        if matches!(
            record.stage,
            OperationStage::Prepared | OperationStage::ProvenUnstarted
        ) {
            let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
            self.check_locked(&cache, &bound)?;
            let cached = cache
                .get(&key)
                .ok_or("scope cache changed during inspection")?;
            let entered = cached.fence.close();
            if cached.record.revision != record.revision
                || (entered && record.stage == OperationStage::Prepared)
            {
                return Ok(Evidence::Unknown(
                    "admission advanced during inspection; recheck original operation".into(),
                ));
            }
            return Ok(record.evidence());
        }
        let scope = record
            .scope
            .clone()
            .ok_or("operation has no attributable scope")?;
        let retained = self.pending_terminal(&record)?;
        let (native, observed) = tokio::time::timeout(self.deadline, async {
            tokio::join!(
                async {
                    if let Some(checkpoint) = retained {
                        Ok(checkpoint)
                    } else {
                        self.native.inspect(record.clone()).await
                    }
                },
                self.scope.inspect(scope)
            )
        })
        .await
        .map_err(|_| "scope/native inspection deadline; state remains uncertain")?;
        self.combine(&bound, record, native?, observed?).await
    }
    pub fn stop(&self, key: OperationKey, epoch: u64) -> ControlFuture {
        let bound = self.capture_control(key, epoch, true, true);
        let owner = self.clone();
        Box::pin(async move { owner.stop_bound(bound?).await })
    }
    async fn stop_bound(&self, bound: BoundScopeControl) -> Result<Evidence> {
        // Retained original authority survives storage failure; never resolve a
        // fresh continuation by key after an await.
        let cached = {
            let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
            self.check_locked(&cache, &bound)?;
            cache
                .get(&bound.control.key)
                .map(|cached| cached.record.clone())
        };
        let record = if let Some(record) = cached {
            record
        } else {
            let Some(record) = self.record(&bound).await? else {
                return Ok(Evidence::NeverStarted);
            };
            record
        };
        if matches!(record.stage, OperationStage::Completed { .. }) {
            return Ok(record.evidence());
        }
        let record = if record.scope.is_none() {
            let Some(record) = self.record(&bound).await? else {
                return Ok(Evidence::NeverStarted);
            };
            record
        } else {
            record
        };
        let Some(scope) = record.scope.clone() else {
            return self.inspect_bound(bound).await;
        };
        self.check_bound(&bound)?;
        let deadline = tokio::time::Instant::now() + self.deadline;
        // These paths are independent: neither a stuck inspector nor one failed
        // stop request prevents the other cancellation paths being attempted.
        let unentered = record.native.is_none() && bound.fence.0.load(Ordering::SeqCst) & 2 == 0;
        let (closed, stopped, native) = tokio::time::timeout_at(deadline, async {
            tokio::join!(
                self.scope.close_admission(scope.clone()),
                self.scope.stop(scope),
                async {
                    if unentered {
                        Ok(NativeCheckpoint {
                            binding: record.binding.clone(),
                            native: None,
                            state: NativeState::NeverStarted,
                        })
                    } else {
                        self.native.cancel(record.clone()).await
                    }
                }
            )
        })
        .await
        .map_err(|_| "stop deadline; quiescence remains unconfirmed")?;
        let observed = stopped?;
        let closed = closed?;
        if closed.scope != observed.scope {
            return Err("scope admission/stop generation conflict".into());
        }
        let native = match native {
            Ok(native) => native,
            Err(error) => self.pending_terminal(&record)?.ok_or(error)?,
        };
        self.combine(&bound, record, native, observed).await
    }
    fn pending_terminal(&self, record: &OperationRecord) -> Result<Option<NativeCheckpoint>> {
        let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
        let Some((completion, proof)) = cache
            .get(record.binding.key())
            .and_then(|cached| cached.terminal.as_ref())
        else {
            return Ok(None);
        };
        proof.verify(record, completion)?;
        Ok(Some(NativeCheckpoint {
            binding: record.binding.clone(),
            native: record.native.clone(),
            state: NativeState::Completed {
                completion: completion.clone(),
                terminal: proof.terminal.clone(),
            },
        }))
    }
    async fn combine(
        &self,
        bound: &BoundScopeControl,
        record: OperationRecord,
        native: NativeCheckpoint,
        observed: ScopeObservation,
    ) -> Result<Evidence> {
        self.check_bound(bound)?;
        native.verify(&record)?;
        let native = self.pending_terminal(&record)?.unwrap_or(native);
        self.scope
            .profile()
            .require(&record.launch.scope_profile, &self.host)?;
        observed.scope.verify(&record.binding)?;
        if record.scope.as_ref() != Some(&observed.scope) {
            return Err("scope observation generation mismatch".into());
        }
        match (&native.state, &observed.state) {
            (NativeState::Unknown { reason }, _) => Ok(Evidence::Unknown(reason.clone())),
            (_, ScopeState::Unknown(reason)) => Ok(Evidence::Unknown(reason.clone())),
            (NativeState::Active, ScopeState::Active)
            | (NativeState::Idle { .. }, ScopeState::Active)
            | (NativeState::Completed { .. }, ScopeState::Active) => Ok(Evidence::Running),
            (
                NativeState::Completed {
                    completion,
                    terminal,
                },
                ScopeState::Quiescent { .. } | ScopeState::NeverAdmitted,
            ) => {
                let proof = CompletionProof {
                    scope: observed.clone(),
                    terminal: terminal.clone(),
                };
                proof.verify(&record, completion)?;
                {
                    let mut cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
                    self.check_locked(&cache, bound)?;
                    let cached = cache
                        .get_mut(record.binding.key())
                        .ok_or("scope completion cache missing")?;
                    if let Some((known, known_proof)) = &cached.terminal {
                        if known != completion || known_proof.terminal != *terminal {
                            return Err("contradictory native completion claim".into());
                        }
                    } else {
                        if cached.fence.claim_terminal().is_err() {
                            return Ok(Evidence::Unknown("stop preceded complete terminal/scope proof; do not invent an outcome".into()));
                        }
                        cached.terminal = Some((completion.clone(), proof.clone()));
                    }
                }
                let committed = self
                    .journal
                    .complete(
                        record.binding.key().clone(),
                        record.binding.epoch(),
                        completion.clone(),
                        proof,
                    )
                    .await?;
                self.remember_inner(committed, Some(bound))?;
                Ok(Evidence::Completed(completion.clone()))
            }
            (NativeState::Idle { .. }, ScopeState::Quiescent { .. })
            | (NativeState::NeverStarted, ScopeState::NeverAdmitted) => {
                // Serialize suspension against a concurrently confirmed terminal
                // pair. No persistence/protocol wait is performed under this lock.
                let pending = {
                    let cache = self.cache.lock().map_err(|_| "scope cache unavailable")?;
                    self.check_locked(&cache, bound)?;
                    let cached = cache
                        .get(record.binding.key())
                        .ok_or("scope stop cache missing")?;
                    if cached.terminal.is_some() {
                        true
                    } else {
                        cached.fence.close();
                        false
                    }
                };
                if pending {
                    let terminal = self
                        .pending_terminal(&record)?
                        .ok_or("terminal claim disappeared")?;
                    return Box::pin(self.combine(bound, record, terminal, observed)).await;
                }
                let proof = StopProof {
                    scope: observed,
                    native,
                };
                let disposition = proof.disposition(&record)?;
                let committed = self
                    .journal
                    .stopped(record.binding.key().clone(), record.binding.epoch(), proof)
                    .await?;
                self.remember_inner(committed, Some(bound))?;
                Ok(if disposition.is_some() {
                    Evidence::Suspended
                } else {
                    Evidence::NeverStarted
                })
            }
            _ => Ok(Evidence::Unknown(
                "native and scope lifecycle evidence contradict one another".into(),
            )),
        }
    }
}
