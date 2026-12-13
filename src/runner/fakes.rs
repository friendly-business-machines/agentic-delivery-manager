//! Scripted in-memory test services. Clone the service across controller lifetimes.
//! Lost fake service evidence is Unknown, never proof that a command did not run.
use super::{ports::*, records::*};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};

#[derive(Clone)]
pub struct Gate(watch::Sender<bool>);
impl Default for Gate {
    fn default() -> Self {
        Self(watch::channel(true).0)
    }
}
impl Gate {
    pub fn open(&self) {
        self.0.send_replace(true);
    }
    pub fn close(&self) {
        self.0.send_replace(false);
    }
    async fn wait(&self) -> Result<()> {
        let mut state = self.0.subscribe();
        state
            .wait_for(|open| *open)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Default)]
pub struct ManualClock(Arc<AtomicU64>);
impl Clock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}
impl ManualClock {
    pub fn advance(&self, by: Duration) -> Result<()> {
        let nanos: u64 = by
            .as_nanos()
            .try_into()
            .map_err(|_| "manual clock duration overflow")?;
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_add(nanos))
            .map_err(|_| "manual clock overflow")?;
        Ok(())
    }
}
type ContextBindings = BTreeMap<(String, Vec<Branch>), Option<TaskId>>;
#[derive(Clone, Default)]
pub struct FakeContexts(Arc<Mutex<ContextBindings>>);
impl FakeContexts {
    pub fn bind(&self, node: &str, lineage: Vec<Branch>, task: Option<TaskId>) {
        self.0.lock().unwrap().insert((node.into(), lineage), task);
    }
}
impl ContextPort for FakeContexts {
    fn task(&self, activation: &TaskActivation) -> Result<Option<TaskId>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(&(activation.node.clone(), activation.lineage.clone()))
            .cloned()
            .unwrap_or_else(|| activation.inherited.task.clone()))
    }
}
#[derive(Clone, Default)]
pub struct FakeExecutor(Arc<Mutex<Ledger>>);
#[derive(Default)]
struct Ledger {
    authoritative: BTreeSet<RunId>,
    epochs: BTreeMap<RunId, u64>,
    operations: BTreeMap<OperationKey, Operation>,
    scripts: BTreeMap<String, VecDeque<Evidence>>,
    delayed_cancellation: bool,
    start_gate: Gate,
    inspection_gate: Gate,
    starts: Vec<DispatchRequest>,
    inspections: Vec<OperationKey>,
    reattachments: Vec<DispatchRequest>,
    suspensions: Vec<OperationKey>,
}
struct Operation {
    generation: u64,
    request: DispatchRequest,
    evidence: Evidence,
    events: mpsc::Sender<Delivery>,
}
impl FakeExecutor {
    /// The fake service promises an authoritative complete ledger for this run.
    pub fn register_run(&self, run: RunId) {
        self.0.lock().unwrap().authoritative.insert(run);
    }
    pub fn script(&self, node: &str, evidence: impl IntoIterator<Item = Evidence>) {
        self.0
            .lock()
            .unwrap()
            .scripts
            .insert(node.into(), evidence.into_iter().collect());
    }
    pub fn delay_cancellation(&self, delay: bool) {
        self.0.lock().unwrap().delayed_cancellation = delay;
    }
    pub fn start_gate(&self) -> Gate {
        self.0.lock().unwrap().start_gate.clone()
    }
    pub fn inspection_gate(&self) -> Gate {
        self.0.lock().unwrap().inspection_gate.clone()
    }
    pub fn starts(&self) -> Vec<DispatchRequest> {
        self.0.lock().unwrap().starts.clone()
    }
    pub fn inspections(&self) -> Vec<OperationKey> {
        self.0.lock().unwrap().inspections.clone()
    }
    pub fn reattachments(&self) -> Vec<DispatchRequest> {
        self.0.lock().unwrap().reattachments.clone()
    }
    pub fn suspensions(&self) -> Vec<OperationKey> {
        self.0.lock().unwrap().suspensions.clone()
    }
    fn bind_control(&self, control: &ExecutionControl) -> Result<Option<u64>> {
        control.validate()?;
        let mut ledger = self.0.lock().unwrap();
        Self::epoch(&mut ledger, &control.key.run, control.epoch)?;
        if let Some(operation) = ledger.operations.get_mut(&control.key) {
            operation.request.epoch = control.epoch;
            Ok(Some(operation.generation))
        } else {
            Ok(None)
        }
    }
    fn epoch(ledger: &mut Ledger, run: &RunId, epoch: u64) -> Result<()> {
        if epoch == 0
            || ledger
                .epochs
                .get(run)
                .is_some_and(|current| *current > epoch)
        {
            return Err("stale fake controller epoch".into());
        }
        ledger.epochs.insert(run.clone(), epoch);
        Ok(())
    }
    fn check_control(
        ledger: &Ledger,
        control: &ExecutionControl,
        generation: Option<u64>,
    ) -> Result<()> {
        if ledger.epochs.get(&control.key.run) != Some(&control.epoch)
            || ledger.operations.get(&control.key).map(|op| op.generation) != generation
        {
            return Err("fake control superseded by epoch or execution generation".into());
        }
        Ok(())
    }
    pub fn set_evidence(&self, key: &OperationKey, evidence: Evidence) -> Result<()> {
        let mut ledger = self.0.lock().unwrap();
        ledger
            .operations
            .get_mut(key)
            .ok_or("unknown fake operation")?
            .evidence = evidence;
        Ok(())
    }
    pub async fn complete(&self, key: &OperationKey, completion: Completion) -> Result<ReceiptAck> {
        let (events, observation) = {
            let mut ledger = self.0.lock().unwrap();
            let op = ledger
                .operations
                .get_mut(key)
                .ok_or("unknown fake operation")?;
            if let Evidence::Completed(previous) = &op.evidence
                && previous != &completion
            {
                return Err("conflicting fake completion".into());
            }
            op.evidence = Evidence::Completed(completion.clone());
            (
                op.events.clone(),
                Observation {
                    key: key.clone(),
                    visit: op.request.visit.clone(),
                    epoch: op.request.epoch,
                    completion,
                },
            )
        };
        // Evidence remains recorded even when the controller/channel is gone.
        let (acknowledgement, response) = tokio::sync::oneshot::channel();
        events
            .send(Delivery {
                observation,
                acknowledgement,
            })
            .await
            .map_err(|_| {
                "controller disconnected; completion retained by fake service".to_owned()
            })?;
        response.await.map_err(|_| {
            "durable acknowledgement lost; completion retained by fake service".to_owned()
        })?
    }
}
impl ExecutionPort for FakeExecutor {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            self.start_gate().wait().await?;
            let mut ledger = self.0.lock().unwrap();
            Self::epoch(&mut ledger, &request.key.run, request.epoch)?;
            if ledger.operations.contains_key(&request.key) {
                return Err("fake operation already started; inspect instead of retrying".into());
            }
            let evidence = ledger
                .scripts
                .get_mut(&request.node)
                .and_then(VecDeque::pop_front)
                .unwrap_or(Evidence::Running);
            if matches!(evidence, Evidence::NeverStarted) {
                return Err("a start script must describe a started operation".into());
            }
            ledger.authoritative.insert(request.key.run.clone());
            ledger.starts.push(request.clone());
            ledger.operations.insert(
                request.key.clone(),
                Operation {
                    generation: 1,
                    request,
                    evidence: evidence.clone(),
                    events,
                },
            );
            Ok(evidence)
        })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        let bound = self.bind_control(&control);
        let this = self.clone();
        Box::pin(async move {
            let generation = bound?;
            let key = &control.key;
            this.0.lock().unwrap().inspections.push(key.clone());
            this.inspection_gate().wait().await?;
            let ledger = this.0.lock().unwrap();
            Self::check_control(&ledger, &control, generation)?;
            Ok(ledger
                .operations
                .get(key)
                .map(|o| o.evidence.clone())
                .unwrap_or_else(|| {
                    if ledger.authoritative.contains(&key.run) {
                        Evidence::NeverStarted
                    } else {
                        Evidence::Unknown(
                            "fake service has no authoritative evidence for this run".into(),
                        )
                    }
                }))
        })
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            let mut ledger = self.0.lock().unwrap();
            if request.epoch == 0
                || ledger
                    .epochs
                    .get(&request.key.run)
                    .is_some_and(|epoch| *epoch > request.epoch)
            {
                return Err("stale fake controller epoch".into());
            }
            let op = ledger
                .operations
                .get_mut(&request.key)
                .ok_or("cannot reattach to an unknown operation")?;
            if op.request.visit != request.visit
                || op.request.context != request.context
                || op.request.node != request.node
                || op.request.lineage != request.lineage
                || op.request.kind != request.kind
                || request.epoch < op.request.epoch
            {
                return Err(
                    "reattachment changed immutable request identity or used an obsolete epoch"
                        .into(),
                );
            }
            if matches!(op.evidence, Evidence::Suspended) {
                op.evidence = Evidence::Running;
            }
            op.generation = op
                .generation
                .checked_add(1)
                .ok_or("fake execution generation exhausted")?;
            op.request = request.clone();
            op.events = events;
            let result = op.evidence.clone();
            ledger.epochs.insert(request.key.run.clone(), request.epoch);
            ledger.reattachments.push(request);
            Ok(result)
        })
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        let bound = self.bind_control(&control);
        let this = self.clone();
        Box::pin(async move {
            let generation = bound?;
            let key = &control.key;
            let mut ledger = this.0.lock().unwrap();
            Self::check_control(&ledger, &control, generation)?;
            ledger.suspensions.push(key.clone());
            let delayed = ledger.delayed_cancellation;
            let authoritative = ledger.authoritative.contains(&key.run);
            if let Some(op) = ledger.operations.get_mut(key) {
                if !delayed && !matches!(op.evidence, Evidence::Completed(_) | Evidence::Unknown(_))
                {
                    op.evidence = Evidence::Suspended;
                }
                return Ok(op.evidence.clone());
            }
            Ok(if authoritative {
                Evidence::NeverStarted
            } else {
                Evidence::Unknown("fake service lost evidence".into())
            })
        })
    }
}
