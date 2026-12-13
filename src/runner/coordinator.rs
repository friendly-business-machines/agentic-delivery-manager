mod issue;
use super::{
    ports::*,
    records::*,
    reducer::{self, Mutation},
};
use crate::{
    model::{Context, Node, Skill},
    run_store::{Archive, RunStore, RunView},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::{AbortHandle, Id, JoinHandle, JoinSet},
};

#[derive(Debug, Clone)]
pub struct Options {
    pub max_in_flight: usize,
    pub event_capacity: usize,
    pub structural_batch: usize,
    pub checkpoint_interval: Duration,
    pub cancellation_grace: Duration,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            max_in_flight: 32,
            event_capacity: 256,
            structural_batch: 128,
            checkpoint_interval: Duration::from_millis(100),
            cancellation_grace: Duration::from_secs(30),
        }
    }
}
#[derive(Debug, Clone)]
pub struct Status {
    /// Last confirmed durable view; not a claim that restored operations are already reconciled.
    pub view: RunView,
    pub problem: Option<String>,
    pub ready: bool,
}
#[derive(Clone)]
pub struct Handle {
    input: mpsc::Sender<Envelope>,
    status: watch::Receiver<Status>,
}
impl Handle {
    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }
    pub async fn changed(&mut self) -> Result<Status> {
        self.status.changed().await.map_err(|e| e.to_string())?;
        Ok(self.status())
    }
    async fn send(&self, input: Input) -> Result<Reply> {
        let (reply, response) = oneshot::channel();
        self.input
            .send(Envelope { input, reply })
            .await
            .map_err(|_| "controller disconnected".to_owned())?;
        response
            .await
            .map_err(|_| "controller disconnected before acknowledgement".to_owned())?
    }
    pub async fn control(&self, command: Control) -> Result<RunView> {
        match self.send(Input::Control(command)).await? {
            Reply::View(view) => Ok(*view),
            _ => Err("unexpected controller reply".into()),
        }
    }
    pub async fn observe(&self, event: Observation) -> Result<ReceiptAck> {
        match self.send(Input::Observation(event)).await? {
            Reply::Receipt(ack) => Ok(ack),
            _ => Err("unexpected controller reply".into()),
        }
    }
    /// Returns success only after a durable quiescent pause (or prior completion).
    pub async fn shutdown(&self) -> Result<RunView> {
        match self.send(Input::Shutdown).await? {
            Reply::View(view) => Ok(*view),
            _ => Err("unexpected controller reply".into()),
        }
    }
}
enum Input {
    Control(Control),
    Observation(Observation),
    Shutdown,
}
enum Reply {
    View(Box<RunView>),
    Receipt(ReceiptAck),
}
impl Reply {
    fn view(view: RunView) -> Self {
        Self::View(Box::new(view))
    }
}
struct Envelope {
    input: Input,
    reply: oneshot::Sender<Result<Reply>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Prepare,
    Publish,
    Start,
    Reattach,
    Inspect,
    Suspend,
}
struct Slot {
    token: Option<TokenId>,
    key: OperationKey,
    purpose: Purpose,
    abort: AbortHandle,
}
struct Effect {
    key: OperationKey,
    visit: VisitId,
    epoch: u64,
    purpose: Purpose,
    result: Result<Evidence>,
    preparation: Option<Box<(Visit, Result<super::issue_preparation::IssuePreparation>)>>,
    publication: Option<std::result::Result<String, super::issue_files::IssueFileError>>,
}

pub struct Runner;
impl Runner {
    pub fn spawn(
        store: RunStore,
        executor: Arc<dyn ExecutionPort>,
        contexts: Arc<dyn ContextPort>,
        clock: Arc<dyn Clock>,
        options: Options,
    ) -> Result<(Handle, JoinHandle<Result<()>>)> {
        if options.max_in_flight == 0
            || options.event_capacity == 0
            || options.structural_batch == 0
            || options.checkpoint_interval.is_zero()
            || options.cancellation_grace.is_zero()
        {
            return Err("runner resource limits must be positive".into());
        }
        if options.event_capacity > tokio::sync::Semaphore::MAX_PERMITS
            || tokio::time::Instant::now()
                .checked_add(options.checkpoint_interval)
                .is_none()
        {
            return Err("runner limits exceed the channel/timer representation".into());
        }
        let state = store.view().state.clone();
        if state
            .visits
            .values()
            .filter(|v| {
                v.operation.is_some()
                    && !matches!(v.status, VisitStatus::Completed | VisitStatus::Abandoned)
            })
            .count()
            > options.max_in_flight
        {
            return Err(
                "execution capacity is smaller than the preserved outstanding operations".into(),
            );
        }
        let runtime = tokio::runtime::Handle::try_current().map_err(|e| e.to_string())?;
        let header = store.view().header.clone();
        let skills = header
            .factory
            .skills
            .iter()
            .map(|(id, skill)| (id.clone(), Arc::new(skill.clone())))
            .collect();
        let (input, receiver) = mpsc::channel(options.event_capacity);
        let (events, deliveries) = mpsc::channel(options.event_capacity);
        let (status, status_rx) = watch::channel(Status {
            view: store.view().clone(),
            problem: None,
            ready: false,
        });
        let last_clock = clock.now();
        let actor = Actor {
            store,
            header,
            state,
            executor,
            contexts,
            clock,
            options,
            skills,
            receiver,
            events,
            deliveries,
            status,
            tasks: JoinSet::new(),
            slots: HashMap::new(),
            issue_waiting: BTreeSet::new(),
            recovering: BTreeSet::new(),
            recover_to_pause: false,
            last_clock,
            stop_started: None,
            grace_reported: false,
            problem: None,
            closing: false,
            stop_polled: BTreeSet::new(),
            cancel_issued: BTreeSet::new(),
            failed_suspensions: BTreeSet::new(),
            initialized: false,
            pause_replies: vec![],
            close_replies: vec![],
        };
        Ok((
            Handle {
                input,
                status: status_rx,
            },
            runtime.spawn(actor.run()),
        ))
    }
}
struct Actor {
    store: RunStore,
    header: FrozenRun,
    state: RunState,
    executor: Arc<dyn ExecutionPort>,
    contexts: Arc<dyn ContextPort>,
    clock: Arc<dyn Clock>,
    options: Options,
    skills: BTreeMap<String, Arc<Skill>>,
    receiver: mpsc::Receiver<Envelope>,
    events: mpsc::Sender<Delivery>,
    deliveries: mpsc::Receiver<Delivery>,
    status: watch::Sender<Status>,
    tasks: JoinSet<Effect>,
    slots: HashMap<Id, Slot>,
    issue_waiting: BTreeSet<TokenId>,
    recovering: BTreeSet<OperationId>,
    recover_to_pause: bool,
    last_clock: Duration,
    stop_started: Option<Duration>,
    grace_reported: bool,
    problem: Option<String>,
    closing: bool,
    stop_polled: BTreeSet<OperationId>,
    cancel_issued: BTreeSet<OperationId>,
    failed_suspensions: BTreeSet<OperationId>,
    initialized: bool,
    pause_replies: Vec<oneshot::Sender<Result<Reply>>>,
    close_replies: Vec<oneshot::Sender<Result<Reply>>>,
}
impl Actor {
    fn view(&self) -> RunView {
        RunView {
            store_version: self.store.view().store_version,
            header: self.header.clone(),
            state: self.state.clone(),
            issues: self.store.view().issues.clone(),
        }
    }
    fn publish(&self) {
        self.status.send_replace(Status {
            view: self.view(),
            problem: self.problem.clone(),
            ready: self.initialized
                && (self.problem.is_some() || !matches!(self.state.phase, Phase::Reconciling)),
        });
    }
    fn key(&self, visit: &Visit) -> Result<OperationKey> {
        Ok(OperationKey {
            run: self.header.run.clone(),
            operation: visit.operation.clone().ok_or("visit has no operation")?,
        })
    }
    fn has_task(&self, key: &OperationKey) -> bool {
        self.slots.values().any(|s| &s.key == key)
    }
    fn abort_clients(&self) {
        // Preempt recovery observers before requesting suspension, not the
        // inspectors that subsequently establish stop completion. Storage
        // uncertainty starts an independent best-effort suspension attempt.
        // Aborting any client is never itself proof of backend quiescence.
        for slot in self.slots.values().filter(|s| {
            matches!(
                s.purpose,
                Purpose::Prepare | Purpose::Start | Purpose::Reattach
            ) || s.purpose == Purpose::Inspect
                && (self.problem.is_some() || !self.cancel_issued.contains(&s.key.operation))
        }) {
            slot.abort.abort();
        }
    }
    fn abort_operation(&self, key: &OperationKey) {
        for slot in self.slots.values().filter(|s| &s.key == key) {
            slot.abort.abort();
        }
    }
    fn arm_stop(&mut self) {
        if self.stop_started.is_none() {
            self.stop_started = Some(self.clock.now());
        }
        self.abort_clients();
    }
    fn spawn_effect(&mut self, visit: &Visit, purpose: Purpose) -> Result<()> {
        if self.spawn_issue_effect(visit, purpose)? {
            return Ok(());
        }
        let key = self.key(visit)?;
        if self.has_task(&key) {
            return Ok(());
        }
        let request = if matches!(purpose, Purpose::Start | Purpose::Reattach) {
            Some(reducer::request(
                &self.header,
                &self.state,
                visit,
                &self.skills,
            )?)
        } else {
            None
        };
        let executor = self.executor.clone();
        let events = self.events.clone();
        let epoch = self.state.epoch;
        let visit_id = visit.id.clone();
        let effect_key = key.clone();
        // Bind control ownership/attempt before task queueing, not when a delayed
        // task finally runs against a potentially replaced backend generation.
        let control = ExecutionControl {
            key: key.clone(),
            epoch,
        };
        let bound_control = match purpose {
            Purpose::Inspect => Some(executor.inspect(control)),
            Purpose::Suspend => Some(executor.suspend(control)),
            _ => None,
        };
        let abort = self.tasks.spawn(async move {
            let result = match purpose {
                Purpose::Prepare | Purpose::Publish => {
                    unreachable!("issue local stages have bounded effects")
                }
                Purpose::Start => {
                    executor
                        .start(request.expect("start request"), events)
                        .await
                }
                Purpose::Reattach => {
                    executor
                        .reattach(request.expect("reattachment request"), events)
                        .await
                }
                Purpose::Inspect | Purpose::Suspend => bound_control.expect("bound control").await,
            };
            Effect {
                key: effect_key,
                visit: visit_id,
                epoch,
                purpose,
                result,
                preparation: None,
                publication: None,
            }
        });
        self.slots.insert(
            abort.id(),
            Slot {
                token: None,
                key,
                purpose,
                abort,
            },
        );
        Ok(())
    }
    async fn save(&mut self, state: RunState, archive: Archive, kind: &str) -> Result<()> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        match self.store.commit(state, archive, kind).await {
            Ok(state) => {
                self.state = state;
                self.publish();
                Ok(())
            }
            Err(error) => {
                self.problem = Some(format!("durable progress cannot be confirmed: {error}"));
                self.arm_stop();
                self.publish();
                Err(self.problem.clone().expect("recorded problem"))
            }
        }
    }
    async fn apply(&mut self, mutation: Mutation, kind: &str) -> Result<()> {
        let dispatch = mutation.dispatch;
        self.save(mutation.state, mutation.archive, kind).await?;
        if matches!(self.state.phase, Phase::Stopping) {
            self.arm_stop();
        }
        if let Some(request) = dispatch {
            let visit = self
                .state
                .visits
                .get(&request.visit)
                .ok_or("committed dispatch visit missing")?
                .clone();
            self.spawn_effect(&visit, Purpose::Start)?;
        }
        Ok(())
    }
    fn chargeable(&self) -> bool {
        if self.state.runtime.clock_paused
            || matches!(self.state.phase, Phase::Paused | Phase::Completed { .. })
        {
            return false;
        }
        if self.header.graph().count_human_wait {
            return true;
        }
        let frontier: Vec<_> = self
            .state
            .tokens
            .values()
            .filter(|t| {
                !matches!(
                    t.position,
                    TokenPosition::WaitingRound { .. } | TokenPosition::Arrived
                )
            })
            .collect();
        frontier.is_empty()
            || !frontier.iter().all(|t| {
                if let TokenPosition::Visiting { visit } = &t.position {
                    self.state
                        .visits
                        .get(visit)
                        .is_some_and(|v| v.question.is_some() && v.completion.is_none())
                } else {
                    false
                }
            })
    }
    async fn account(&mut self) -> Result<()> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        let now = self.clock.now();
        let delta = now
            .checked_sub(self.last_clock)
            .ok_or("monotonic clock moved backwards")?;
        let mut state = self.state.clone();
        if self.chargeable() {
            state.runtime.consumed = state
                .runtime
                .consumed
                .checked_add(delta)
                .ok_or("workflow duration overflow")?;
        }
        self.last_clock = now;
        if matches!(state.phase, Phase::Completed { .. }) {
            return Ok(());
        }
        if !state.runtime.exhausted
            && self
                .header
                .graph()
                .max_runtime_seconds
                .is_some_and(|max| state.runtime.consumed >= Duration::from_secs(max))
        {
            state.runtime.exhausted = true;
            state.runtime.handler_context = state
                .tokens
                .values()
                .find(|t| t.ancestry.is_empty())
                .map(|t| t.context.clone());
            state.phase = if state.uncertain.is_empty() {
                Phase::Stopping
            } else {
                Phase::ReconciliationRequired
            };
            state.pause_reason = Some("workflow runtime exhausted".into());
            state.clean_checkpoint = false;
            for round in state.rounds.values_mut() {
                round.abandoned = true;
            }
        }
        if state != self.state {
            self.save(state, Archive::default(), "clock_checkpoint")
                .await?;
        }
        if matches!(self.state.phase, Phase::Stopping) {
            self.arm_stop();
        }
        Ok(())
    }
    async fn begin_recovery(&mut self, resume: bool) -> Result<()> {
        self.account().await?;
        self.stop_polled.clear();
        self.cancel_issued.clear();
        self.stop_started = None;
        self.grace_reported = false;
        if matches!(self.state.phase, Phase::Completed { .. }) {
            return Ok(());
        }
        // Reconciling is a temporary phase, not permission to resume. Preserve
        // effective/automatic pauses even if a prior controller crashed while
        // rechecking them. Explicit Resume clears the clock pause and rejects
        // exhausted routes before reaching this method with resume=true.
        self.recover_to_pause = !resume
            && (self.state.runtime.clock_paused
                || matches!(self.state.phase, Phase::Paused | Phase::Stopping)
                || self.state.administrative_hold
                || self
                    .state
                    .tokens
                    .values()
                    .any(|t| matches!(t.position, TokenPosition::Blocked { .. })));
        self.recovering = self
            .state
            .visits
            .values()
            .filter(|v| {
                v.operation.is_some()
                    && !matches!(v.status, VisitStatus::Completed | VisitStatus::Abandoned)
            })
            .filter_map(|v| v.operation.clone())
            .collect();
        if self.recovering.is_empty() {
            return Ok(());
        }
        let mut state = self.state.clone();
        state.phase = Phase::Reconciling;
        state.clean_checkpoint = false;
        self.save(state, Archive::default(), "reconcile_started")
            .await?;
        for visit in self.state.visits.values().cloned().collect::<Vec<_>>() {
            if visit
                .operation
                .as_ref()
                .is_some_and(|op| self.recovering.contains(op))
            {
                self.spawn_effect(&visit, Purpose::Inspect)?;
            }
        }
        Ok(())
    }
    async fn finish_recovery(&mut self) -> Result<()> {
        if !matches!(self.state.phase, Phase::Reconciling)
            || !self.recovering.is_empty()
            || !self.state.uncertain.is_empty()
        {
            return Ok(());
        }
        let mut state = self.state.clone();
        let stopping = self.recover_to_pause
            || state.administrative_hold
            || state.runtime.exhausted && !state.runtime.handler_started;
        state.phase = if stopping {
            Phase::Stopping
        } else {
            Phase::Running
        };
        self.save(state, Archive::default(), "reconcile_finished")
            .await?;
        if stopping {
            self.arm_stop();
        }
        Ok(())
    }
    async fn historical(&self, id: &VisitId) -> Result<Option<Visit>> {
        let ordinal: u64 = id
            .as_str()
            .strip_prefix("visit-")
            .ok_or("unknown visit identity")?
            .parse()
            .map_err(|_| "invalid visit identity")?;
        let root = self
            .store
            .directory()
            .parent()
            .ok_or("missing state root")?;
        let page = RunStore::history(
            root,
            &self.header.run,
            self.state.revision,
            ordinal.saturating_sub(1),
            1,
        )
        .await?;
        Ok(page.visits.into_iter().find(|v| &v.id == id))
    }
    async fn observation(&mut self, event: Observation) -> Result<ReceiptAck> {
        if event.key.run != self.header.run {
            return Err("completion names a different run".into());
        }
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        let Some(visit) = self.state.visits.get(&event.visit).cloned() else {
            let old = self
                .historical(&event.visit)
                .await?
                .ok_or("unknown completion visit")?;
            return if old.operation.as_ref() == Some(&event.key.operation)
                && old.completion.as_ref() == Some(&event.completion)
            {
                Ok(ReceiptAck {
                    revision: self.state.revision,
                    duplicate: true,
                })
            } else {
                Err("stale, abandoned, or conflicting completion".into())
            };
        };
        if visit.operation.as_ref() != Some(&event.key.operation) || event.epoch != self.state.epoch
        {
            return Err("foreign operation or obsolete observer epoch".into());
        }
        self.account().await?;
        let mutation =
            reducer::complete(&self.header, &self.state, &event.visit, event.completion)?;
        let duplicate = mutation.is_none();
        if let Some(mutation) = mutation {
            self.apply(mutation, "completion").await?;
        }
        self.recovering.remove(&event.key.operation);
        self.abort_operation(&event.key);
        self.finish_recovery().await?;
        Ok(ReceiptAck {
            revision: self.state.revision,
            duplicate,
        })
    }
    async fn choice(&mut self, input: HumanChoice) -> Result<()> {
        if input.run != self.header.run {
            return Err("choice names a different run".into());
        }
        let completion = Completion::Human {
            choice: input.choice,
        };
        if let Some(question) = self.state.questions.get(&input.question) {
            if question.visit != input.visit {
                return Err("choice names an obsolete question/visit".into());
            }
        } else {
            return Err("choice for an obsolete or already answered question".into());
        }
        self.account().await?;
        if let Some(mutation) =
            reducer::complete(&self.header, &self.state, &input.visit, completion)?
        {
            self.apply(mutation, "human_choice").await?;
        }
        Ok(())
    }
    async fn pump(&mut self) -> Result<()> {
        for _ in 0..self.options.structural_batch {
            if self.problem.is_some() || self.closing || !reducer::can_advance(&self.state) {
                break;
            }
            self.account().await?;
            if !reducer::can_advance(&self.state) {
                break;
            }
            if let Some(id) = self
                .state
                .visits
                .values()
                .find(|v| v.status == VisitStatus::Completed)
                .map(|v| v.id.clone())
            {
                let mutation = reducer::advance_pending(&self.header, &self.state, &id)?;
                self.apply(mutation, "pending_transition").await?;
                continue;
            }
            if let Some(visit) = self
                .state
                .visits
                .values()
                .find(|v| {
                    v.status == VisitStatus::Intent
                        && v.completion.is_none()
                        && v.operation.as_ref().is_some_and(|op| {
                            self.store
                                .view()
                                .issues
                                .operations
                                .get(op)
                                .is_some_and(|r| {
                                    r.stage == super::issue_records::IssueSendStage::Prepared
                                })
                        })
                        && v.operation.as_ref().is_some_and(|op| {
                            !self.has_task(&OperationKey {
                                run: self.header.run.clone(),
                                operation: op.clone(),
                            })
                        })
                })
                .cloned()
            {
                self.spawn_effect(&visit, Purpose::Start)?;
                continue;
            }
            if let Some(id) = self
                .state
                .tokens
                .values()
                .find(|t| matches!(t.position, TokenPosition::Blocked { .. }))
                .map(|t| t.id.clone())
            {
                let mutation = reducer::retry_blocked(&self.header, &self.state, &id)?;
                self.apply(mutation, "exhausted_pathway").await?;
                break;
            }
            let mut ready: Vec<_> = self
                .state
                .tokens
                .values()
                .filter(|t| {
                    matches!(
                        t.position,
                        TokenPosition::Ready | TokenPosition::NeedsContext
                    )
                })
                .map(|t| t.id.clone())
                .collect();
            if let Some(cursor) = &self.state.scheduling_cursor {
                ready.sort_by_key(|id| (id <= cursor, id.clone()));
            }
            let mut planned = None;
            let mut preparing = false;
            for id in ready {
                if self.issue_waiting.contains(&id)
                    || self.slots.values().any(|s| s.token.as_ref() == Some(&id))
                {
                    continue;
                }
                let token = &self.state.tokens[&id];
                let node = self
                    .header
                    .graph()
                    .node(&token.node)
                    .ok_or("missing ready node")?;
                if matches!(
                    node,
                    Node::Agent { .. } | Node::Command { .. } | Node::Issue { .. }
                ) && (self
                    .state
                    .visits
                    .values()
                    .filter(|v| {
                        v.operation.is_some()
                            && matches!(v.status, VisitStatus::Intent | VisitStatus::Running)
                    })
                    .count()
                    + self
                        .slots
                        .values()
                        .filter(|slot| {
                            slot.purpose == Purpose::Prepare
                                && !self.state.visits.values().any(|visit| {
                                    visit.operation.as_ref() == Some(&slot.key.operation)
                                })
                        })
                        .count()
                    >= self.options.max_in_flight
                    || self.slots.len() >= self.options.max_in_flight)
                {
                    continue;
                }
                let task = if node.context() == Context::Task {
                    self.contexts.task(&TaskActivation {
                        run: self.header.run.clone(),
                        token: id.clone(),
                        node: token.node.clone(),
                        inherited: token.context.clone(),
                        lineage: token.lineage.clone(),
                    })?
                } else {
                    None
                };
                if matches!(node, Node::Issue { .. })
                    && (node.context() != Context::Task || task.is_some())
                {
                    self.start_issue_preparation(&id, task).await?;
                    preparing = true;
                    break;
                }
                if let Some(mutation) =
                    reducer::activate(&self.header, &self.state, &id, task, &self.skills)?
                {
                    planned = Some(mutation);
                    break;
                }
            }
            let Some(mutation) = planned else {
                if preparing {
                    continue;
                }
                break;
            };
            self.apply(mutation, "activation").await?;
        }
        if reducer::can_advance(&self.state) {
            let active = self.state.visits.values().any(|v| {
                v.operation.is_some()
                    && matches!(v.status, VisitStatus::Intent | VisitStatus::Running)
            }) || self
                .state
                .tokens
                .values()
                .any(|t| matches!(t.position, TokenPosition::Ready));
            let phase = if active {
                Phase::Running
            } else {
                Phase::Waiting
            };
            if phase != self.state.phase {
                let mut state = self.state.clone();
                state.phase = phase;
                self.save(state, Archive::default(), "frontier_waiting")
                    .await?;
            }
        }
        tokio::task::yield_now().await;
        Ok(())
    }
    async fn unknown(&mut self, operation: &OperationId, reason: String) -> Result<()> {
        let mut state = self.state.clone();
        state.uncertain.insert(operation.clone(), reason.clone());
        if state.runtime.clock_paused {
            state.runtime.clock_paused = false;
            state.runtime.unmeasured_tail = true;
        }
        state.phase = Phase::ReconciliationRequired;
        state.pause_reason = Some(format!("operation {operation}: {reason}"));
        state.clean_checkpoint = false;
        self.recovering.remove(operation);
        self.save(state, Archive::default(), "operation_uncertain")
            .await?;
        self.arm_stop();
        Ok(())
    }
    async fn effect(&mut self, effect: Effect) -> Result<()> {
        if self.problem.is_some() {
            return Ok(());
        }
        if effect.purpose == Purpose::Prepare {
            self.account().await?;
            return self.accept_issue_preparation(effect).await;
        }
        let Some(visit) = self.state.visits.get(&effect.visit).cloned() else {
            self.recovering.remove(&effect.key.operation);
            return Ok(());
        };
        if effect.epoch != self.state.epoch
            || visit.operation.as_ref() != Some(&effect.key.operation)
        {
            return Ok(());
        }
        if visit.completion.is_some() {
            self.recovering.remove(&effect.key.operation);
            self.finish_recovery().await?;
            return Ok(());
        }
        self.account().await?;
        if effect.purpose == Purpose::Publish {
            return self.accept_issue_publication(effect, &visit).await;
        }
        let evidence = match effect.result {
            Ok(e) => e,
            Err(e) => {
                self.unknown(&effect.key.operation, e).await?;
                return Ok(());
            }
        };
        if let Evidence::IssueCompleted {
            result,
            external_started,
        } = evidence
        {
            if !matches!(
                self.header.graph().node(&visit.node),
                Some(Node::Issue { .. })
            ) {
                self.unknown(
                    &effect.key.operation,
                    "typed issue result for a non-issue visit".into(),
                )
                .await?;
                return Ok(());
            }
            return self
                .accept_issue_result(&visit, *result, external_started)
                .await;
        }
        if let Evidence::Completed(completion) = evidence {
            let result = self
                .observation(Observation {
                    key: effect.key.clone(),
                    visit: effect.visit,
                    epoch: effect.epoch,
                    completion,
                })
                .await;
            if let Err(reason) = result
                && self.problem.is_none()
            {
                self.unknown(&effect.key.operation, reason).await?;
            }
            return Ok(());
        }
        if let Evidence::Unknown(reason) = evidence {
            self.unknown(&effect.key.operation, reason).await?;
            return Ok(());
        }
        let stopping = matches!(
            self.state.phase,
            Phase::Stopping | Phase::ReconciliationRequired
        ) || self.state.administrative_hold
            || self.recover_to_pause
            || self.state.runtime.exhausted && !self.state.runtime.handler_started;
        let mut state = self.state.clone();
        let current = state
            .visits
            .get_mut(&visit.id)
            .ok_or("missing effect visit")?;
        state.uncertain.remove(&effect.key.operation);
        let mut next = None;
        match evidence {
            Evidence::NeverStarted => {
                if current.started || matches!(effect.purpose, Purpose::Start | Purpose::Reattach) {
                    self.unknown(
                        &effect.key.operation,
                        "contradictory never-started evidence".into(),
                    )
                    .await?;
                    return Ok(());
                }
                if stopping {
                    current.status = VisitStatus::Suspended;
                    self.recovering.remove(&effect.key.operation);
                } else {
                    current.status = VisitStatus::Intent;
                    if matches!(
                        self.header.graph().node(&visit.node),
                        Some(Node::Issue { .. })
                    ) {
                        // A prepared issue is safe but waits for the complete
                        // recovery barrier before its one send is authorized.
                        self.recovering.remove(&effect.key.operation);
                    } else {
                        next = Some(Purpose::Start);
                    }
                }
            }
            Evidence::Suspended => {
                current.started = true;
                current.status = VisitStatus::Suspended;
                if stopping {
                    self.recovering.remove(&effect.key.operation);
                } else {
                    next = Some(Purpose::Reattach);
                }
            }
            Evidence::Running => {
                if state.runtime.clock_paused {
                    state.runtime.clock_paused = false;
                    state.runtime.unmeasured_tail = true;
                }
                current.started = true;
                current.status = VisitStatus::Running;
                if stopping {
                    if !matches!(state.phase, Phase::ReconciliationRequired) {
                        state.phase = Phase::Stopping;
                    }
                    self.recovering.remove(&effect.key.operation);
                } else if effect.purpose == Purpose::Inspect {
                    next = Some(Purpose::Reattach);
                } else if matches!(effect.purpose, Purpose::Start | Purpose::Reattach) {
                    self.recovering.remove(&effect.key.operation);
                }
            }
            _ => unreachable!("completed and unknown evidence handled above"),
        }
        state.clean_checkpoint = false;
        if state != self.state {
            self.save(state, Archive::default(), "operation_evidence")
                .await?;
        }
        if matches!(self.state.phase, Phase::Stopping) {
            self.arm_stop();
        }
        if let Some(purpose) = next {
            let visit = self.state.visits[&visit.id].clone();
            self.spawn_effect(&visit, purpose)?;
        }
        self.finish_recovery().await?;
        Ok(())
    }
    async fn pause(&mut self) -> Result<()> {
        self.account().await?;
        if matches!(self.state.phase, Phase::Completed { .. }) {
            return Ok(());
        }
        self.abort_clients();
        self.stop_polled.clear();
        self.cancel_issued.clear();
        self.stop_started = None;
        self.grace_reported = false;
        let mut state = self.state.clone();
        state.administrative_hold = true;
        if !matches!(state.phase, Phase::Paused) {
            state.phase = if state.uncertain.is_empty() {
                Phase::Stopping
            } else {
                Phase::ReconciliationRequired
            };
            state.clean_checkpoint = false;
        }
        state.pause_reason = Some("administrative pause".into());
        self.save(state, Archive::default(), "pause_requested")
            .await?;
        self.arm_stop();
        Ok(())
    }
    async fn resume(&mut self) -> Result<()> {
        self.account().await?;
        if !matches!(self.state.phase, Phase::Paused) {
            return Err("resume requires a quiescent paused run".into());
        }
        if self
            .state
            .tokens
            .values()
            .any(|t| matches!(t.position, TokenPosition::Blocked { .. }))
        {
            return Err("pathway allowance exhausted; resume cannot reset it".into());
        }
        if self.state.runtime.exhausted
            && !self.state.runtime.handler_started
            && self.header.graph().on_runtime_limit.is_none()
        {
            return Err("runtime exhausted without a handler; resume cannot reset it".into());
        }
        let mut state = self.state.clone();
        state.administrative_hold = false;
        state.runtime.clock_paused = false;
        state.pause_reason = None;
        state.clean_checkpoint = false;
        if state.runtime.exhausted && !state.runtime.handler_started && state.tokens.is_empty() {
            self.handler_token(&mut state)?;
        } else {
            state.phase = Phase::Running;
        }
        self.stop_started = None;
        self.grace_reported = false;
        self.recover_to_pause = false;
        self.save(state, Archive::default(), "resume_requested")
            .await?;
        self.begin_recovery(true).await
    }
    fn handler_token(&self, state: &mut RunState) -> Result<()> {
        let node = self
            .header
            .graph()
            .on_runtime_limit
            .clone()
            .ok_or("no runtime handler")?;
        let context = state
            .runtime
            .handler_context
            .clone()
            .ok_or("runtime handler context missing")?;
        let (id, _) = state.allocate("token")?;
        let id = TokenId::new(id)?;
        state.tokens.insert(
            id.clone(),
            Token {
                id,
                node,
                context,
                ancestry: vec![],
                lineage: vec![],
                position: TokenPosition::Ready,
            },
        );
        state.runtime.handler_started = true;
        state.runtime.clock_paused = false;
        state.phase = Phase::Running;
        state.clean_checkpoint = false;
        Ok(())
    }
    async fn settle(&mut self) -> Result<()> {
        if self.problem.is_some() {
            for visit in self
                .state
                .visits
                .values()
                .filter(|v| v.operation.is_some() && v.completion.is_none())
                .cloned()
                .collect::<Vec<_>>()
            {
                let key = self.key(&visit)?;
                if !self.has_task(&key) && self.failed_suspensions.insert(key.operation) {
                    self.spawn_effect(&visit, Purpose::Suspend)?;
                }
            }
            if self.stop_started.is_some_and(|start| {
                self.clock.now().saturating_sub(start) >= self.options.cancellation_grace
            }) {
                self.grace_reported = true;
            }
            return Ok(());
        }
        self.finish_recovery().await?;
        if !matches!(
            self.state.phase,
            Phase::Stopping | Phase::ReconciliationRequired
        ) {
            return Ok(());
        }
        let pending: Vec<_> = self
            .state
            .visits
            .values()
            .filter(|v| {
                v.operation.as_ref().is_some_and(|operation| {
                    matches!(v.status, VisitStatus::Intent | VisitStatus::Running)
                        // A canceled recovery inspector still needs fresh
                        // quiescence evidence, even for a cached suspended visit.
                        || self.recovering.contains(operation)
                })
            })
            .cloned()
            .collect();
        for visit in &pending {
            let key = self.key(visit)?;
            if !self.has_task(&key)
                && !self.state.uncertain.contains_key(&key.operation)
                && self.stop_polled.insert(key.operation.clone())
            {
                let purpose = if self.cancel_issued.insert(key.operation) {
                    Purpose::Suspend
                } else {
                    Purpose::Inspect
                };
                self.spawn_effect(visit, purpose)?;
            }
        }
        if pending.is_empty()
            && self.state.uncertain.is_empty()
            && self.recovering.is_empty()
            && self.slots.is_empty()
        {
            self.account().await?;
            let mut state = self.state.clone();
            let mut archive = Archive::default();
            if state.runtime.exhausted && !state.runtime.handler_started {
                for mut visit in state.visits.values().cloned() {
                    if visit.status != VisitStatus::Completed {
                        visit.status = VisitStatus::Abandoned;
                    }
                    archive.visits.push(visit);
                }
                archive.questions.extend(state.questions.values().cloned());
                for mut round in state.rounds.values().cloned() {
                    round.abandoned = true;
                    archive.rounds.push(round);
                }
                state.visits.clear();
                state.tokens.clear();
                state.questions.clear();
                state.rounds.clear();
                self.recovering.clear();
                if !state.administrative_hold && self.header.graph().on_runtime_limit.is_some() {
                    self.handler_token(&mut state)?;
                } else {
                    state.phase = Phase::Paused;
                    state.runtime.clock_paused = true;
                    state.clean_checkpoint = true;
                }
            } else {
                state.phase = Phase::Paused;
                state.runtime.clock_paused = true;
                state.clean_checkpoint = true;
            }
            self.save(state, archive, "quiescent_checkpoint").await?;
            if reducer::can_advance(&self.state) {
                self.stop_started = None;
                self.grace_reported = false;
                self.recover_to_pause = false;
            }
        }
        if self.stop_started.is_some_and(|start| {
            self.clock.now().saturating_sub(start) >= self.options.cancellation_grace
        }) && !matches!(self.state.phase, Phase::Paused | Phase::Completed { .. })
            && !self.grace_reported
        {
            let mut state = self.state.clone();
            state.phase = Phase::ReconciliationRequired;
            state.pause_reason = Some("cancellation grace expired; quiescence unconfirmed".into());
            state.clean_checkpoint = false;
            self.save(state, Archive::default(), "cancellation_grace_expired")
                .await?;
            self.grace_reported = true;
        }
        Ok(())
    }
    fn flush_pause_replies(&mut self) {
        let result = if let Some(problem) = &self.problem {
            Some(Err(problem.clone()))
        } else if matches!(self.state.phase, Phase::Paused | Phase::Completed { .. }) {
            Some(Ok(()))
        } else if matches!(self.state.phase, Phase::ReconciliationRequired)
            && (self.grace_reported || !self.state.uncertain.is_empty())
        {
            Some(Err(self
                .state
                .pause_reason
                .clone()
                .unwrap_or_else(|| "quiescence unconfirmed".into())))
        } else {
            None
        };
        if let Some(result) = result {
            let view = self.view();
            for reply in self.pause_replies.drain(..) {
                let _ = reply.send(result.clone().map(|_| Reply::view(view.clone())));
            }
        }
    }
    async fn command(&mut self, envelope: Envelope) {
        let Envelope { input, reply } = envelope;
        if matches!(input, Input::Shutdown) {
            self.closing = true;
            self.receiver.close();
            while let Ok(pending) = self.receiver.try_recv() {
                let _ = pending
                    .reply
                    .send(Err("controller shutdown is in progress".into()));
            }
            self.close_replies.push(reply);
            if self.problem.is_none()
                && let Err(error) = self.pause().await
            {
                self.problem = Some(error);
                self.arm_stop();
                self.publish();
            } else if self.problem.is_some() {
                self.arm_stop();
            }
            return;
        }
        if let Some(problem) = &self.problem {
            let _ = reply.send(Err(problem.clone()));
            return;
        }
        match input {
            Input::Observation(event) => {
                let result = self.observation(event).await.map(Reply::Receipt);
                let _ = reply.send(result);
            }
            Input::Control(Control::Pause) => {
                if !self.pause_replies.is_empty() {
                    let _ = reply.send(Err("pause acknowledgement is already pending".into()));
                } else {
                    match self.pause().await {
                        Ok(()) => self.pause_replies.push(reply),
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
            }
            Input::Control(command) => {
                let result = match command {
                    Control::Resume => self.resume().await,
                    Control::Tick => {
                        self.issue_waiting.clear();
                        self.stop_polled.clear();
                        self.account().await
                    }
                    Control::Reconcile => {
                        self.issue_waiting.clear();
                        self.begin_recovery(false).await
                    }
                    Control::Choice(choice) => self.choice(choice).await,
                    Control::Pause => unreachable!(),
                };
                let result = result.map(|_| Reply::view(self.view()));
                let _ = reply.send(result);
            }
            Input::Shutdown => unreachable!(),
        }
    }
    fn freeze(&mut self, reason: String) {
        if self.problem.is_none() {
            self.problem = Some(reason);
            self.arm_stop();
            self.publish();
        }
    }
    async fn run(mut self) -> Result<()> {
        self.last_clock = self.clock.now();
        if self.state.clean_checkpoint
            && !matches!(self.state.phase, Phase::Paused | Phase::Completed { .. })
        {
            let mut state = self.state.clone();
            state.clean_checkpoint = false;
            let _ = self
                .save(state, Archive::default(), "controller_active")
                .await;
        }
        if let Err(e) = self.begin_recovery(false).await {
            self.freeze(e);
        }
        self.initialized = true;
        self.publish();
        let mut interval = tokio::time::interval(self.options.checkpoint_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if self.problem.is_none()
                && let Err(e) = self.pump().await
            {
                self.freeze(format!("runner stopped: {e}"));
            }
            if let Err(e) = self.settle().await {
                self.freeze(e);
            }
            self.flush_pause_replies();
            let can_close = matches!(self.state.phase, Phase::Paused | Phase::Completed { .. })
                || self.tasks.is_empty()
                    && (self.problem.is_some()
                        || matches!(self.state.phase, Phase::ReconciliationRequired))
                || self.grace_reported;
            if self.closing && can_close {
                self.tasks.abort_all();
                while self.tasks.join_next().await.is_some() {}
                let result = if let Some(problem) = &self.problem {
                    Err(problem.clone())
                } else if matches!(self.state.phase, Phase::Paused | Phase::Completed { .. }) {
                    Ok(())
                } else {
                    Err("shutdown is unclean; quiescence could not be confirmed".into())
                };
                let view = self.view();
                let closed = self.store.close().await;
                let result = result.and(closed);
                for reply in self.close_replies {
                    let _ = reply.send(result.clone().map(|_| Reply::view(view.clone())));
                }
                return result;
            }
            enum Wake {
                Input(Option<Envelope>),
                Delivery(Option<Delivery>),
                Effect(Option<std::result::Result<(Id, Effect), tokio::task::JoinError>>),
                Tick,
            }
            let wake = tokio::select! {
                input = self.receiver.recv(), if !self.closing => Wake::Input(input),
                delivery = self.deliveries.recv() => Wake::Delivery(delivery),
                effect = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => Wake::Effect(effect),
                _ = interval.tick() => Wake::Tick,
            };
            match wake {
                Wake::Input(Some(envelope)) => self.command(envelope).await,
                Wake::Input(None) => {
                    self.closing = true;
                    if self.problem.is_none()
                        && let Err(e) = self.pause().await
                    {
                        self.problem = Some(e);
                        self.publish();
                    }
                    if self.problem.is_some() {
                        self.arm_stop();
                    }
                }
                Wake::Delivery(Some(delivery)) => {
                    let result = self.observation(delivery.observation).await;
                    let _ = delivery.acknowledgement.send(result);
                }
                Wake::Delivery(None) => {}
                Wake::Effect(Some(Ok((id, effect)))) => {
                    self.slots.remove(&id);
                    if let Err(e) = self.effect(effect).await {
                        self.freeze(e);
                    }
                }
                Wake::Effect(Some(Err(error))) => {
                    let slot = self.slots.remove(&error.id());
                    if !error.is_cancelled()
                        && let Some(slot) = slot
                    {
                        if matches!(slot.purpose, Purpose::Prepare | Purpose::Publish) {
                            self.freeze(
                                if slot.purpose == Purpose::Prepare {
                                    "issue preparation task failed before send"
                                } else {
                                    "issue artifact task failed; durable result retained"
                                }
                                .into(),
                            );
                            continue;
                        }
                        if !self.state.visits.values().any(|v| {
                            v.operation.as_ref() == Some(&slot.key.operation)
                                && v.completion.is_none()
                        }) {
                            continue;
                        }
                        let issue = self.state.visits.values().any(|visit| {
                            visit.operation.as_ref() == Some(&slot.key.operation)
                                && matches!(
                                    self.header.graph().node(&visit.node),
                                    Some(Node::Issue { .. })
                                )
                        });
                        let reason = if issue {
                            "issue execution task failed; effect unknown".into()
                        } else {
                            format!("adapter task failed: {error}")
                        };
                        let _ = self.unknown(&slot.key.operation, reason).await;
                    }
                }
                Wake::Effect(None) => {}
                Wake::Tick => {
                    self.issue_waiting.clear();
                    self.stop_polled.clear();
                    if self.problem.is_none()
                        && let Err(e) = self.account().await
                    {
                        self.freeze(e);
                    }
                }
            }
        }
    }
}
