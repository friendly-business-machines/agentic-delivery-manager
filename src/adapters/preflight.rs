//! Explicit whole-workflow preparation and per-admission revalidation. This layer
//! does not discover/install harnesses, create a journal, or schedule graph work.
//! Registered drivers must implement their durable native lifecycle contract.
use super::{
    contracts::*,
    journal::AdapterJournal,
    ledger::OperationStage,
    profiles::{AdapterRegistry, LiveDriver},
    scope::ExecutionScope,
};
use crate::{
    model::{Context, Node, SessionPolicy},
    run_store::RunStore,
    runner::{ports::*, records::*},
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
#[derive(Debug, Clone)]
pub struct LiveConfiguration {
    pub host: String,
    /// Exactly the process-capable nodes of the selected frozen workflow.
    pub launches: BTreeMap<String, LaunchBinding>,
    pub preparation_deadline: Duration,
    pub max_records: usize,
}
impl LiveConfiguration {
    fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty()
            || self.preparation_deadline.is_zero()
            || self.max_records == 0
            || tokio::time::Instant::now()
                .checked_add(self.preparation_deadline)
                .is_none()
        {
            return Err("invalid live preparation bounds".into());
        }
        Ok(())
    }
}
/// Trusted host integration, invoked ONLY by explicit live preparation/admission.
/// Verify actual executable/version/protocol, cwd and policy identities, explicit
/// authority/credential readiness and frozen-resource availability. No workflow
/// prompt, interactive login, installation/update or skill script is permitted.
/// Harmless isolated profile probes must be bounded and independently stopped.
/// No permissive default verifier is supplied.
pub trait PreparationVerifier: Send + Sync {
    fn verify(
        &self,
        header: Arc<FrozenRun>,
        node: Node,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ()>;
}
#[derive(Clone)]
struct PreparedNode {
    definition: Node,
    launch: LaunchBinding,
    driver: Arc<dyn LiveDriver>,
}
struct Slot {
    node: String,
    visit: VisitId,
    epoch: u64,
    binding: Option<OperationBinding>,
    closed: Arc<AtomicBool>,
}
pub struct PreparedWorkflow {
    header: Arc<FrozenRun>,
    epoch: AtomicU64,
    journal: Arc<AdapterJournal>,
    registry: Arc<AdapterRegistry>,
    scope: Arc<dyn ExecutionScope>,
    verifier: Arc<dyn PreparationVerifier>,
    configuration: LiveConfiguration,
    nodes: BTreeMap<String, PreparedNode>,
    slots: Mutex<BTreeMap<OperationKey, Slot>>,
}
/// Requires an owned writable store and checks every process-capable node before
/// returning a port, including later branches and all limit/runtime handlers.
/// Human nodes use the runner gateway and require no native executable binding.
pub async fn prepare_live(
    store: &RunStore,
    journal: Arc<AdapterJournal>,
    registry: Arc<AdapterRegistry>,
    scope: Option<Arc<dyn ExecutionScope>>,
    verifier: Arc<dyn PreparationVerifier>,
    configuration: LiveConfiguration,
) -> Result<PreparedWorkflow> {
    configuration.validate()?;
    let header = Arc::new(store.view().header.clone());
    header.validate()?;
    let epoch = store.view().state.epoch;
    if epoch == 0 {
        return Err("live preparation requires writer ownership".into());
    }
    let scope = scope.ok_or("execution-scope provider required")?;
    let mut nodes = BTreeMap::new();
    // Complete pure metadata pass BEFORE any verifier callbacks.
    for node in &header.graph().nodes {
        let (harness, reuse) = match node {
            Node::Agent { agent, session, .. } => (
                header.factory.agents[agent].harness.as_str(),
                *session == SessionPolicy::ReuseTask,
            ),
            Node::Command { .. } => ("command", false),
            _ => continue,
        };
        let launch = configuration
            .launches
            .get(node.id())
            .ok_or_else(|| format!("missing launch binding for node {}", node.id()))?;
        launch.validate()?;
        let command = matches!(node, Node::Command { .. });
        if launch.adapter != harness
            || launch.project != header.project
            || launch.environment != header.environment
            || launch.factory_fingerprint.as_str() != header.fingerprint
            || (!command && launch.model.is_none())
            || (command && launch.model.is_some())
        {
            return Err(format!(
                "launch binding does not match frozen node {}",
                node.id()
            ));
        }
        let profile = registry.require(launch, &configuration.host, reuse, Some(scope.as_ref()))?;
        if !command {
            profile.capabilities.require(reuse)?;
        }
        nodes.insert(
            node.id().to_owned(),
            PreparedNode {
                definition: node.clone(),
                launch: launch.clone(),
                driver: registry.driver(harness)?,
            },
        );
    }
    if nodes.len() != configuration.launches.len() {
        return Err("launch configuration names non-process or unselected nodes".into());
    }
    if journal.directory() != store.directory() {
        return Err("live journal and writer directories differ".into());
    }
    let evidence = journal.snapshot().await?;
    if evidence.registration.run != header.run
        || evidence.registration.project != header.project
        || evidence.registration.environment != header.environment
        || evidence.registration.factory_fingerprint.as_str() != header.fingerprint
    {
        return Err("live journal does not match selected frozen run".into());
    }
    tokio::time::timeout(configuration.preparation_deadline, async {
        for node in nodes.values() {
            verifier
                .verify(header.clone(), node.definition.clone(), node.launch.clone())
                .await
                .map_err(|_| {
                    format!(
                        "live prerequisites unavailable for node {}",
                        node.definition.id()
                    )
                })?;
        }
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "whole-workflow preparation deadline")??;
    // A mutable external scope profile must still agree after awaited checks.
    for node in nodes.values() {
        registry.require(
            &node.launch,
            &configuration.host,
            matches!(
                node.definition,
                Node::Agent {
                    session: SessionPolicy::ReuseTask,
                    ..
                }
            ),
            Some(scope.as_ref()),
        )?;
    }
    let mut slots = BTreeMap::new();
    for visit in store.view().state.visits.values() {
        if nodes.contains_key(&visit.node)
            && let Some(operation) = &visit.operation
        {
            if let Some(record) = evidence.operations.get(operation) {
                let record = if record.binding.epoch() < epoch {
                    journal
                        .claim_current(record.binding.key().clone(), epoch)
                        .await?
                } else {
                    record.clone()
                };
                if record.launch != nodes[&visit.node].launch {
                    return Err("retained operation launch profile changed".into());
                }
                nodes[&visit.node].driver.bind_prepared(record)?;
            }
            slots.insert(
                OperationKey {
                    run: header.run.clone(),
                    operation: operation.clone(),
                },
                Slot {
                    node: visit.node.clone(),
                    visit: visit.id.clone(),
                    epoch,
                    binding: None,
                    closed: Arc::new(AtomicBool::new(true)),
                },
            );
        }
    }
    if slots.len() > configuration.max_records {
        return Err("live identity retention exhausted".into());
    }
    Ok(PreparedWorkflow {
        header,
        epoch: AtomicU64::new(epoch),
        journal,
        registry,
        scope,
        verifier,
        configuration,
        nodes,
        slots: Mutex::new(slots),
    })
}
impl PreparedWorkflow {
    pub fn header(&self) -> &FrozenRun {
        &self.header
    }
    pub fn launch(&self, node: &str) -> Result<&LaunchBinding> {
        self.nodes
            .get(node)
            .map(|n| &n.launch)
            .ok_or_else(|| "node has no prepared process launch".into())
    }
    /// Explicitly rebind a retained service to a replacement local writer. This
    /// repeats whole-workflow prerequisites; it neither resumes nor prompts work.
    pub async fn rebind_writer(&self, store: &RunStore) -> Result<()> {
        let previous = self.epoch.load(Ordering::SeqCst);
        let next = store.view().state.epoch;
        if store.view().header != *self.header
            || store.directory() != self.journal.directory()
            || next <= previous
        {
            return Err("replacement writer does not match frozen run or advance epoch".into());
        }
        {
            let slots = self
                .slots
                .lock()
                .map_err(|_| "live routing state unavailable")?;
            for slot in slots.values() {
                slot.closed.store(true, Ordering::SeqCst);
            }
        }
        tokio::time::timeout(self.configuration.preparation_deadline, async {
            for node in self.nodes.values() {
                self.registry.require(
                    &node.launch,
                    &self.configuration.host,
                    matches!(
                        node.definition,
                        Node::Agent {
                            session: SessionPolicy::ReuseTask,
                            ..
                        }
                    ),
                    Some(self.scope.as_ref()),
                )?;
                self.verifier
                    .verify(
                        self.header.clone(),
                        node.definition.clone(),
                        node.launch.clone(),
                    )
                    .await
                    .map_err(|_| "replacement-writer prerequisites unavailable")?;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|_| "replacement-writer preparation deadline")??;
        for node in self.nodes.values() {
            self.registry.require(
                &node.launch,
                &self.configuration.host,
                matches!(
                    node.definition,
                    Node::Agent {
                        session: SessionPolicy::ReuseTask,
                        ..
                    }
                ),
                Some(self.scope.as_ref()),
            )?;
        }
        let snapshot = self.journal.snapshot().await?;
        for visit in store.view().state.visits.values() {
            if let Some(operation) = &visit.operation
                && let Some(node) = self.nodes.get(&visit.node)
                && let Some(record) = snapshot.operations.get(operation)
            {
                let record = self
                    .journal
                    .claim_current(record.binding.key().clone(), next)
                    .await?;
                if record.launch != node.launch {
                    return Err("retained operation launch profile changed".into());
                }
                node.driver.bind_prepared(record)?;
            }
        }
        let slots = self
            .slots
            .lock()
            .map_err(|_| "live routing state unavailable")?;
        self.epoch
            .compare_exchange(previous, next, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "writer rebind superseded")?;
        // Include reservations constructed while prerequisite checks were pending.
        for slot in slots.values() {
            slot.closed.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
    fn check_request(
        header: &FrozenRun,
        epoch: u64,
        node: &PreparedNode,
        request: &DispatchRequest,
    ) -> Result<OperationBinding> {
        if request.key.run != header.run
            || request.context.proposal != header.proposal
            || request.epoch != epoch
        {
            return Err("foreign or stale live request".into());
        }
        if node.definition.context() == Context::Task && request.context.task.is_none() {
            return Err("task context is required before live dispatch".into());
        }
        match (&node.definition, &request.kind) {
            (
                Node::Agent {
                    agent,
                    outcomes,
                    session,
                    ..
                },
                RequestKind::Agent {
                    agent: actual,
                    harness,
                    instructions,
                    outcomes: declared,
                    skills,
                    policy,
                    ..
                },
            ) => {
                let frozen = &header.factory.agents[agent];
                if actual != agent
                    || harness != &frozen.harness
                    || instructions != &frozen.instructions
                    || declared != outcomes
                    || policy != session
                    || skills.len() != frozen.skills.len()
                    || frozen.skills.iter().any(|name| {
                        skills
                            .get(name)
                            .is_none_or(|skill| skill.as_ref() != &header.factory.skills[name])
                    })
                {
                    return Err("agent request differs from frozen preflight".into());
                }
            }
            (Node::Command { argv, .. }, RequestKind::Command { argv: actual })
                if argv == actual => {}
            _ => return Err("request kind or argv differs from frozen preflight".into()),
        }
        OperationBinding::bind(request, &node.launch)
    }
    pub async fn revalidate(&self, request: &DispatchRequest) -> Result<OperationBinding> {
        let deadline = tokio::time::Instant::now() + self.configuration.preparation_deadline;
        let node = self
            .nodes
            .get(&request.node)
            .ok_or("node was not preflighted")?;
        let header = self.header.clone();
        let epoch = self.epoch.load(Ordering::SeqCst);
        let checked_node = node.clone();
        let checked_request = request.clone();
        // Captured skills can be large. Equality/canonical hashing must not hold a
        // port-constructor or service mutex, nor monopolize a Tokio I/O worker.
        let work = tokio::task::spawn_blocking(move || {
            Self::check_request(&header, epoch, &checked_node, &checked_request)
        });
        let binding = tokio::time::timeout_at(deadline, work)
            .await
            .map_err(|_| "admission binding deadline")?
            .map_err(|_| "binding worker failed")??;
        self.registry.require(
            &node.launch,
            &self.configuration.host,
            matches!(
                node.definition,
                Node::Agent {
                    session: SessionPolicy::ReuseTask,
                    ..
                }
            ),
            Some(self.scope.as_ref()),
        )?;
        tokio::time::timeout_at(
            deadline,
            self.verifier.verify(
                self.header.clone(),
                node.definition.clone(),
                node.launch.clone(),
            ),
        )
        .await
        .map_err(|_| "admission prerequisite deadline")?
        .map_err(|_| "admission prerequisites changed or unavailable")?;
        self.registry.require(
            &node.launch,
            &self.configuration.host,
            matches!(
                node.definition,
                Node::Agent {
                    session: SessionPolicy::ReuseTask,
                    ..
                }
            ),
            Some(self.scope.as_ref()),
        )?;
        Ok(binding)
    }
    fn reserve(&self, request: &DispatchRequest) -> Result<Arc<AtomicBool>> {
        if request.key.run != self.header.run
            || request.context.proposal != self.header.proposal
            || request.epoch != self.epoch.load(Ordering::SeqCst)
            || !self.nodes.contains_key(&request.node)
        {
            return Err("foreign or stale live reservation".into());
        }
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| "live routing state unavailable")?;
        if request.epoch != self.epoch.load(Ordering::SeqCst) {
            return Err("stale live reservation after writer handoff".into());
        }
        let old_binding = if let Some(old) = slots.get(&request.key) {
            if old.node != request.node || old.visit != request.visit || old.epoch > request.epoch {
                return Err("live operation identity changed".into());
            }
            old.closed.store(true, Ordering::SeqCst);
            old.binding.clone()
        } else {
            if slots.len() >= self.configuration.max_records {
                return Err("live identity retention exhausted".into());
            }
            None
        };
        let closed = Arc::new(AtomicBool::new(false));
        slots.insert(
            request.key.clone(),
            Slot {
                node: request.node.clone(),
                visit: request.visit.clone(),
                epoch: request.epoch,
                binding: old_binding,
                closed: closed.clone(),
            },
        );
        Ok(closed)
    }
    fn invoke(
        &self,
        request: DispatchRequest,
        events: tokio::sync::mpsc::Sender<Delivery>,
        reattach: bool,
    ) -> PortFuture<'_, Evidence> {
        let reservation = self.reserve(&request);
        Box::pin(async move {
            let closed = reservation?;
            let binding = self.revalidate(&request).await?;
            let existing = self
                .journal
                .snapshot()
                .await?
                .operations
                .get(&request.key.operation)
                .cloned();
            let record = if let Some(record) = existing {
                if request.epoch > record.binding.epoch() {
                    self.journal
                        .claim(request.clone(), self.nodes[&request.node].launch.clone())
                        .await?
                } else {
                    record
                        .binding
                        .verify(&request, &self.nodes[&request.node].launch)?;
                    record
                }
            } else {
                self.journal
                    .prepare(request.clone(), self.nodes[&request.node].launch.clone())
                    .await?
            };
            if !reattach
                && !matches!(
                    record.stage,
                    OperationStage::Prepared | OperationStage::ProvenUnstarted
                )
            {
                return Err("existing admission requires inspection, not another start".into());
            }
            let invocation = {
                let mut slots = self
                    .slots
                    .lock()
                    .map_err(|_| "live routing state unavailable")?;
                let slot = slots
                    .get_mut(&request.key)
                    .ok_or("live operation disappeared")?;
                if closed.load(Ordering::SeqCst)
                    || !Arc::ptr_eq(&closed, &slot.closed)
                    || request.epoch != self.epoch.load(Ordering::SeqCst)
                {
                    return Err("live admission superseded by stop or replacement".into());
                }
                if slot
                    .binding
                    .as_ref()
                    .is_some_and(|old| !old.same_payload(&binding))
                {
                    return Err("live operation payload changed".into());
                }
                slot.binding = Some(binding);
                let driver = &self.nodes[&request.node].driver;
                driver.bind_prepared(record)?;
                if reattach {
                    driver.reattach(request, events)
                } else {
                    driver.start(request, events)
                }
            };
            invocation.await
        })
    }
    fn control(&self, control: ExecutionControl, stop: bool) -> Result<ControlFuture> {
        control.validate()?;
        if control.key.run != self.header.run || control.epoch != self.epoch.load(Ordering::SeqCst)
        {
            return Err("stale or foreign prepared controller".into());
        }
        let key = &control.key;
        let slots = self
            .slots
            .lock()
            .map_err(|_| "live routing state unavailable")?;
        if control.epoch != self.epoch.load(Ordering::SeqCst) {
            return Err("stale prepared controller after writer handoff".into());
        }
        let slot = slots
            .get(key)
            .ok_or("unknown live operation; no inferred node or adapter")?;
        if slot.epoch > control.epoch {
            return Err("stale prepared operation epoch".into());
        }
        if stop {
            slot.closed.store(true, Ordering::SeqCst);
        }
        let driver = &self.nodes[&slot.node].driver;
        // Keep routing ownership locked through concrete binding, never through I/O.
        Ok(if stop {
            driver.suspend(control)
        } else {
            driver.inspect(control)
        })
    }
}
impl ExecutionPort for PreparedWorkflow {
    fn start(
        &self,
        request: DispatchRequest,
        events: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.invoke(request, events, false)
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.invoke(request, events, true)
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        match self.control(control, false) {
            Ok(bound) => bound,
            Err(error) => Box::pin(async { Err(error) }),
        }
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        match self.control(control, true) {
            Ok(bound) => bound,
            Err(error) => Box::pin(async { Err(error) }),
        }
    }
}
