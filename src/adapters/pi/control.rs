//! Independent Pi native inspection/cancellation. This never certifies managed
//! descendants: ScopeCoordinator must pair every native checkpoint with its scope.
use super::{
    profile::{self, SessionExpectation},
    result::OutcomeCandidate,
    turn::{self, PiTurnClient, PiTurnOwner, TurnConfig},
};
use crate::{
    adapters::{
        contracts::OperationBinding,
        ledger::{OperationRecord, OperationStage},
        lifecycle::{NativeCheckpoint, NativeControl, NativeState},
        transport::{InputGate, RpcEvents, RpcPeer},
    },
    runner::{ports::*, records::*},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
struct Slot {
    binding: OperationBinding,
    request: Arc<DispatchRequest>,
    peer: RpcPeer,
    expected: SessionExpectation,
    gate: InputGate,
    stopping: AtomicBool,
    turn: Mutex<Option<PiTurnClient>>,
}
enum BoundNative {
    Live(Arc<Slot>),
    Closed(Box<NativeCheckpoint>),
}
pub struct PiNativeControl {
    slots: Mutex<BTreeMap<OperationKey, Arc<Slot>>>,
    capacity: usize,
    deadline: Duration,
}
impl PiNativeControl {
    pub fn new(capacity: usize, deadline: Duration) -> Result<Self> {
        if capacity == 0
            || deadline.is_zero()
            || tokio::time::Instant::now().checked_add(deadline).is_none()
        {
            return Err("invalid Pi native control bounds".into());
        }
        Ok(Self {
            slots: Mutex::new(BTreeMap::new()),
            capacity,
            deadline,
        })
    }
    /// Register retained stop authority before awaiting setup/prompt I/O. The
    /// actual scoped child, not a supplied PID locator, supplies process identity.
    pub async fn register(
        &self,
        record: OperationRecord,
        request: Arc<DispatchRequest>,
        peer: RpcPeer,
        expected: SessionExpectation,
        gate: InputGate,
    ) -> Result<()> {
        expected.validate()?;
        let checked = record.clone();
        let original = request.clone();
        tokio::task::spawn_blocking(move || checked.binding.verify(&original, &checked.launch))
            .await
            .map_err(|_| "Pi control binding worker failed")??;
        if record.scope.as_ref() != Some(peer.scope())
            || record.launch.model.as_ref() != Some(&expected.model)
        {
            return Err("Pi native control scope/model mismatch".into());
        }
        if let Some(session) = &record.pi_session {
            let owned = session.plan.expectation(&record.launch)?;
            if session.witness.is_none()
                || expected.id != owned.id
                || expected.file != owned.file
                || expected.directory != owned.directory
            {
                return Err("Pi native control lacks owned session binding".into());
            }
        } else if profile::managed_profile(&record.launch.profile) {
            return Err("Pi native control requires durable session plan".into());
        }
        let slot = Arc::new(Slot {
            binding: record.binding.clone(),
            request,
            peer,
            expected,
            gate,
            stopping: AtomicBool::new(false),
            turn: Mutex::new(None),
        });
        Self::validate(&slot, &record)?;
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| "Pi native control map unavailable")?;
        if slots.contains_key(record.binding.key()) {
            return Err("Pi native control already owns operation; inspect it".into());
        }
        if slots.len() >= self.capacity {
            return Err("Pi native control capacity exhausted".into());
        }
        slots.insert(record.binding.key().clone(), slot);
        Ok(())
    }
    fn validate(slot: &Slot, record: &OperationRecord) -> Result<()> {
        if !slot.binding.same_payload(&record.binding)
            || record.scope.as_ref() != Some(slot.peer.scope())
            || record.native.as_ref().is_some_and(|native| {
                native.scope != *slot.peer.scope()
                    || native.process.as_ref().is_some_and(|process| {
                        process.pid != slot.peer.process_id()
                            || process.generation != slot.peer.scope().native_generation
                    })
                    || native
                        .session
                        .as_ref()
                        .is_some_and(|id| id != &slot.expected.id)
                    || native
                        .session_file
                        .as_ref()
                        .is_some_and(|file| Some(file) != slot.expected.file.as_ref())
            })
        {
            return Err("Pi native control generation/session changed".into());
        }
        Ok(())
    }
    fn slot(&self, record: &OperationRecord) -> Result<Arc<Slot>> {
        let slot = self
            .slots
            .lock()
            .map_err(|_| "Pi native control map unavailable")?
            .get(record.binding.key())
            .cloned()
            .ok_or("Pi native connection unavailable; do not replay")?;
        Self::validate(&slot, record)?;
        Ok(slot)
    }
    fn bind(&self, record: &OperationRecord) -> Result<BoundNative> {
        let slots = self
            .slots
            .lock()
            .map_err(|_| "Pi native control map unavailable")?;
        if let Some(slot) = slots.get(record.binding.key()) {
            Self::validate(slot, record)?;
            return Ok(BoundNative::Live(slot.clone()));
        }
        // A durable joint stop proof is not a mere session/header witness. Once
        // the original pipe was reaped/released it remains native evidence, but
        // NEVER substitutes for ScopeCoordinator's fresh independent scope proof.
        if let OperationStage::Quiescent { continuable } = record.stage
            && let Some(proof) = &record.stop_proof
            && proof.disposition(record)? == Some(continuable)
        {
            return Ok(BoundNative::Closed(Box::new(NativeCheckpoint {
                binding: record.binding.clone(),
                native: record.native.clone(),
                state: NativeState::Idle { continuable },
            })));
        }
        Err("Pi native connection unavailable; do not replay".into())
    }
    /// The registered irreversible gate is installed before the submitter starts;
    /// a stop during deferred setup cannot leave a different prompt gate open.
    pub async fn start_turn(
        &self,
        mut config: TurnConfig,
        events: RpcEvents,
    ) -> Result<(PiTurnClient, PiTurnOwner)> {
        let slot = self.slot(&config.record)?;
        config.admission = slot.gate.clone();
        let (client, owner) = turn::start(config, slot.peer.clone(), events).await?;
        let mut current = slot.turn.lock().map_err(|_| "Pi turn state unavailable")?;
        if current.is_some() {
            client.close_admission();
            return Err("Pi initial turn already registered".into());
        }
        *current = Some(client.clone());
        Ok((client, owner))
    }
    /// Only callers that already hold durable quiescent/completed evidence may
    /// release a closed connection's in-memory slot. Evidence stays in the journal.
    pub fn forget_closed(&self, record: &OperationRecord) -> Result<()> {
        let slot = self.slot(record)?;
        if slot.peer.exit().is_none()
            || !matches!(
                record.stage,
                OperationStage::Completed { .. } | OperationStage::Quiescent { .. }
            )
        {
            return Err("Pi connection still owned or not durably quiescent".into());
        }
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| "Pi native control map unavailable")?;
        if slots
            .get(record.binding.key())
            .is_none_or(|current| !Arc::ptr_eq(current, &slot))
        {
            return Err("Pi connection generation changed before release".into());
        }
        slots.remove(record.binding.key());
        Ok(())
    }
    async fn idle(
        record: &OperationRecord,
        retired: bool,
        deadline: tokio::time::Instant,
    ) -> NativeState {
        // A continuation uses a new child/pipe generation in the same owned
        // session. Retiring the original child prevents already-running abort
        // futures or queued old frames from affecting that replacement.
        let continuable = retired
            && matches!(
                tokio::time::timeout_at(deadline, super::sessions::inspect_retained_input(record))
                    .await,
                Ok(Ok(_))
            );
        NativeState::Idle { continuable }
    }
    async fn verify_closed(
        &self,
        mut proof: Box<NativeCheckpoint>,
        record: &OperationRecord,
    ) -> NativeCheckpoint {
        if matches!(proof.state, NativeState::Idle { continuable: true }) {
            proof.state =
                Self::idle(record, true, tokio::time::Instant::now() + self.deadline).await;
        }
        *proof
    }
    async fn terminal(slot: &Slot, record: &OperationRecord) -> Option<NativeState> {
        if slot.stopping.load(Ordering::SeqCst)
            || matches!(record.stage, OperationStage::Quiescent { .. })
        {
            return None;
        }
        let snapshot = slot.turn.lock().ok()?.as_ref()?.snapshot();
        snapshot.candidate()?;
        let request = slot.request.clone();
        // The inspected record can predate facts committed by the owned event
        // pump while the idle RPC was in flight. Overlay ONLY that pump's exact
        // already-persisted input facts, never inferred history/idle state.
        let mut original = record.clone();
        let input = original.current_input_slot().as_mut()?;
        if snapshot.input.as_ref() != Some(&input.identity()) {
            return None;
        }
        if let Some(disposition) = snapshot.acceptance {
            input
                .transition(super::super::inputs::InputState::Accepted { disposition })
                .ok()?;
        }
        input.observed |= snapshot.observed_input;
        let result = tokio::task::spawn_blocking(move || {
            let mut request = (*request).clone();
            request.epoch = original.binding.epoch();
            let candidate = OutcomeCandidate::parse(&request, &original, &snapshot).ok()?;
            let (completion, terminal) = candidate.terminal(&original, &snapshot).ok()?;
            Some(NativeState::Completed {
                completion,
                terminal,
            })
        })
        .await
        .ok()
        .flatten();
        if slot.stopping.load(Ordering::SeqCst) {
            None
        } else {
            result
        }
    }
    async fn settled_terminal(slot: &Slot, record: &OperationRecord) -> Option<NativeState> {
        let mut client = slot.turn.lock().ok()?.as_ref()?.clone();
        record.current_input()?;
        loop {
            let snapshot = client.snapshot();
            if snapshot.problem.is_some()
                || slot.stopping.load(Ordering::SeqCst)
                || matches!(record.stage, OperationStage::Quiescent { .. })
            {
                return None;
            }
            if snapshot.acceptance.is_some() && snapshot.settled.is_some() {
                break;
            }
            client.changed().await.ok()?;
        }
        Self::terminal(slot, record).await
    }
    async fn inspect_slot(&self, slot: Arc<Slot>, record: OperationRecord) -> NativeCheckpoint {
        let deadline = tokio::time::Instant::now() + self.deadline;
        let stopped = slot.stopping.load(Ordering::SeqCst)
            || matches!(record.stage, OperationStage::Quiescent { .. });
        let state = if slot.peer.exit().is_some() {
            if stopped {
                Self::idle(&record, true, deadline).await
            } else {
                unknown("Pi process exited without a durable/correlated operation result")
            }
        } else {
            match tokio::time::timeout(self.deadline, profile::read_state(&slot.peer)).await {
                Ok(Ok(state)) => {
                    if state.require_identity(&slot.expected).is_err()
                        || (record.launch.profile == profile::OAUTH_LOW_PROFILE
                            && (state.thinking_level != "low"
                                || state
                                    .model
                                    .get("maxTokens")
                                    .and_then(serde_json::Value::as_u64)
                                    != Some(512)))
                    {
                        unknown("Pi state has foreign session/model identity")
                    } else if state.is_streaming
                        || state.is_compacting
                        || state.pending_message_count != 0
                    {
                        NativeState::Active
                    } else if let Ok(Some(terminal)) =
                        tokio::time::timeout_at(deadline, Self::settled_terminal(&slot, &record))
                            .await
                    {
                        terminal
                    } else if slot.stopping.load(Ordering::SeqCst)
                        || matches!(record.stage, OperationStage::Quiescent { .. })
                    {
                        Self::idle(&record, false, deadline).await
                    } else {
                        unknown(
                            "Pi is idle without an attributable declared result; do not reprompt",
                        )
                    }
                }
                _ => unknown("Pi native inspector unavailable; original scope must be checked"),
            }
        };
        NativeCheckpoint {
            binding: record.binding,
            native: record.native,
            state,
        }
    }
    async fn cancel_slot(&self, slot: Arc<Slot>, record: OperationRecord) -> NativeCheckpoint {
        let deadline = tokio::time::Instant::now() + self.deadline;
        // All stop controls are attempted independently, even if one callback is
        // stalled/unsupported. The first queued write clears native follow-ups.
        let controls = async {
            let (clear, retry, abort) = tokio::join!(
                profile::clear_queue(&slot.peer),
                profile::control(&slot.peer, "abort_retry", json!({})),
                profile::control(&slot.peer, "abort", json!({}))
            );
            clear?;
            retry?;
            abort?;
            let state = profile::stopping_state(&slot.peer).await?;
            state.require(&slot.expected)?;
            Ok::<_, String>(())
        };
        let controlled = tokio::select! {biased;_ = slot.peer.exited()=>false,result=tokio::time::timeout_at(deadline,controls)=>matches!(result,Ok(Ok(())))};
        // Parent exit can establish only the native half. Descendants/remote work
        // still require the independent scope provider's matching positive proof.
        if !controlled && slot.peer.exit().is_none() {
            let _ = tokio::time::timeout_at(deadline, slot.peer.exited()).await;
        }
        let state = if record.native.is_none() {
            unknown("Pi stop lacks durable native acceptance identity")
        } else if controlled || slot.peer.exit().is_some() {
            Self::idle(&record, slot.peer.exit().is_some(), deadline).await
        } else {
            unknown("Pi cancellation/idle deadline; no quiescence claim")
        };
        NativeCheckpoint {
            binding: record.binding,
            native: record.native,
            state,
        }
    }
}
fn unknown(reason: &str) -> NativeState {
    NativeState::Unknown {
        reason: reason.into(),
    }
}
impl NativeControl for PiNativeControl {
    fn inspect(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        let bound = self.bind(&record);
        Box::pin(async move {
            match bound? {
                BoundNative::Live(slot) => Ok(self.inspect_slot(slot, record).await),
                BoundNative::Closed(proof) => Ok(self.verify_closed(proof, &record).await),
            }
        })
    }
    fn cancel(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        let bound = self.bind(&record);
        if let Ok(BoundNative::Live(slot)) = &bound {
            slot.stopping.store(true, Ordering::SeqCst);
            slot.gate.close();
        }
        Box::pin(async move {
            match bound? {
                BoundNative::Live(slot) => Ok(self.cancel_slot(slot, record).await),
                BoundNative::Closed(proof) => Ok(self.verify_closed(proof, &record).await),
            }
        })
    }
}
