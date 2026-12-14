//! Portable execution records. Handles, clocks, and adapter objects never enter these types.
use crate::{
    decisions::{CounterRecord, TraversalCounts},
    model::{Context, Limits, Node, ResolvedFactory, TerminalResult},
    validation::validate_workflow_in_factory,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    sync::Arc,
    time::Duration,
};

pub type Result<T> = std::result::Result<T, String>;

fn branch_regions(graph: &crate::model::Workflow) -> BTreeMap<Branch, BTreeSet<String>> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for route in &graph.routes {
        edges
            .entry(route.source.clone())
            .or_default()
            .insert(route.target.clone());
        if let Some(handler) = &route.on_limit {
            edges
                .entry(route.source.clone())
                .or_default()
                .insert(handler.clone());
        }
    }
    for node in &graph.nodes {
        match node {
            Node::Fork { id, branches, .. } => {
                edges
                    .entry(id.clone())
                    .or_default()
                    .extend(branches.iter().cloned());
            }
            Node::Join { id, next, .. } => {
                edges.entry(id.clone()).or_default().insert(next.clone());
            }
            _ => {}
        }
    }
    let mut regions = BTreeMap::new();
    for node in &graph.nodes {
        if let Node::Fork { id, branches, join } = node {
            for entry in branches {
                let mut seen = BTreeSet::new();
                let mut queue = VecDeque::from([entry.clone()]);
                while let Some(current) = queue.pop_front() {
                    if current == *join || !seen.insert(current.clone()) {
                        continue;
                    }
                    if let Some(next) = edges.get(&current) {
                        queue.extend(next.iter().cloned());
                    }
                }
                regions.insert(
                    Branch {
                        fork: id.clone(),
                        entry: entry.clone(),
                    },
                    seen,
                );
            }
        }
    }
    regions
}
macro_rules! identities {
    ($($name:ident),+ $(,)?) => {$ (
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self> {
                let value = value.into();
                if value.trim().is_empty() || value.len() > 256 { return Err(concat!(stringify!($name), " must have 1..256 UTF-8 bytes and not be blank").into()); }
                Ok(Self(value))
            }
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl TryFrom<String> for $name { type Error = String; fn try_from(value: String) -> Result<Self> { Self::new(value) } }
        impl From<$name> for String { fn from(value: $name) -> Self { value.0 } }
        impl fmt::Display for $name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) } }
    )+};
}
identities!(
    RunId,
    ProposalId,
    TaskId,
    TokenId,
    VisitId,
    OperationId,
    QuestionId,
    RoundId,
    SessionId
);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(try_from = "FrozenRunWire")]
pub struct FrozenRun {
    pub format_version: u32,
    pub run: RunId,
    pub proposal: ProposalId,
    pub project: String,
    pub environment: String,
    pub workflow: String,
    pub fingerprint: String,
    pub factory: Arc<ResolvedFactory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starting: Option<crate::triggers::StartingContext>,
}
/// Header wire dispatch is independent from the version-specific SQLite schema.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrozenRunWire {
    format_version: u32,
    run: RunId,
    proposal: ProposalId,
    project: String,
    environment: String,
    workflow: String,
    fingerprint: String,
    factory: Arc<ResolvedFactory>,
    #[serde(default, deserialize_with = "explicit_starting")]
    starting: Option<crate::triggers::StartingContext>,
}
fn explicit_starting<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<crate::triggers::StartingContext>, D::Error> {
    crate::triggers::StartingContext::deserialize(deserializer).map(Some)
}
impl TryFrom<FrozenRunWire> for FrozenRun {
    type Error = String;
    fn try_from(wire: FrozenRunWire) -> Result<Self> {
        if wire.format_version < 3 && wire.starting.is_some() {
            return Err("starting context requires header format 3".into());
        }
        if !matches!(
            (wire.format_version, wire.factory.schema_version),
            (1, 1) | (2, 2) | (3, 3)
        ) {
            return Err("unsupported or mismatched state/factory version".into());
        }
        Ok(Self {
            format_version: wire.format_version,
            run: wire.run,
            proposal: wire.proposal,
            project: wire.project,
            environment: wire.environment,
            workflow: wire.workflow,
            fingerprint: wire.fingerprint,
            factory: wire.factory,
            starting: wire.starting,
        })
    }
}
impl FrozenRun {
    pub fn new(
        factory: ResolvedFactory,
        workflow: impl Into<String>,
        run: RunId,
        proposal: ProposalId,
        project: impl Into<String>,
        environment: impl Into<String>,
    ) -> Result<Self> {
        let value = Self {
            format_version: factory.schema_version,
            fingerprint: factory.fingerprint().map_err(|e| e.to_string())?,
            factory: Arc::new(factory),
            workflow: workflow.into(),
            run,
            proposal,
            project: project.into(),
            environment: environment.into(),
            starting: None,
        };
        value.validate()?;
        Ok(value)
    }
    pub fn starting_issue(&self) -> Option<&crate::issues::IssueRef> {
        self.starting
            .as_ref()
            .and_then(|context| context.origin.issue())
    }
    pub fn issue_connection<'a>(&'a self, declared: &'a str) -> Option<&'a str> {
        if declared == crate::issues::STARTING_CONNECTION {
            self.starting_issue().map(|issue| issue.connection.as_str())
        } else {
            Some(declared)
        }
    }
    pub fn graph(&self) -> &crate::model::Workflow {
        &self.factory.workflows[&self.workflow].graph
    }
    pub fn validate(&self) -> Result<()> {
        if !matches!(
            (self.format_version, self.factory.schema_version),
            (1, 1) | (2, 2) | (3, 3)
        ) {
            return Err("unsupported or mismatched state/factory version".into());
        }
        if self.project.trim().is_empty() || self.environment.trim().is_empty() {
            return Err("project and environment identities must not be blank".into());
        }
        if self.factory.fingerprint().map_err(|e| e.to_string())? != self.fingerprint {
            return Err("factory fingerprint mismatch".into());
        }
        if !self.factory.workflows.contains_key(&self.workflow) {
            return Err("unknown selected workflow".into());
        }
        if let Some(starting) = &self.starting {
            starting.validate(&self.factory, &self.workflow)?;
        }
        for (name, connection) in &self.factory.issue_trackers {
            crate::issues::validate_connection_name(name)?;
            connection.validate()?;
        }
        for (key, agent) in &self.factory.agents {
            if key != &agent.id
                || agent.id.trim().is_empty()
                || agent.harness.trim().is_empty()
                || agent.instructions.trim().is_empty()
            {
                return Err("invalid frozen agent".into());
            }
            let mut selected = BTreeSet::new();
            for skill in &agent.skills {
                if !selected.insert(skill) || !self.factory.skills.contains_key(skill) {
                    return Err("invalid frozen skill selection".into());
                }
            }
        }
        for (key, skill) in &self.factory.skills {
            if key != &skill.name {
                return Err("invalid frozen skill identity".into());
            }
        }
        for (key, sourced) in &self.factory.workflows {
            if key != &sourced.graph.id {
                return Err("invalid frozen workflow identity".into());
            }
            let normalized = validate_workflow_in_factory(
                sourced.graph.clone(),
                &sourced.source,
                &self.factory.agents,
                self.factory.schema_version,
                &self.factory.issue_trackers,
                &Limits::default(),
            )
            .map_err(|e| e.to_string())?;
            if normalized != sourced.graph {
                return Err("frozen graph is not normalized".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VisitContext {
    pub proposal: ProposalId,
    pub task: Option<TaskId>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub fork: String,
    pub entry: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TokenPosition {
    Ready,
    NeedsContext,
    Visiting { visit: VisitId },
    WaitingRound { round: RoundId },
    Arrived,
    Blocked { outcome: String },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub id: TokenId,
    pub node: String,
    pub context: VisitContext,
    pub ancestry: Vec<RoundId>,
    pub lineage: Vec<Branch>,
    pub position: TokenPosition,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Round {
    pub id: RoundId,
    pub fork_visit: VisitId,
    pub fork: String,
    pub join: String,
    pub parent: TokenId,
    pub children: BTreeMap<String, TokenId>,
    pub arrived: BTreeSet<TokenId>,
    pub abandoned: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Completion {
    Issue {
        outcome: crate::issues::Outcome,
        result_fingerprint: String,
        external_started: bool,
    },
    Agent {
        outcome: String,
    },
    Command {
        exit: Option<i32>,
    },
    /// An unsolicited native termination after launch. Administrative interruption
    /// is separate adapter evidence and must not be turned into this completion.
    CommandSignaled {
        signal: crate::decisions::SignalNumber,
        core_dumped: bool,
    },
    Human {
        choice: String,
    },
}
impl Completion {
    pub fn outcome(&self, node: &Node) -> Result<String> {
        let outcome = match (self, node) {
            (
                Self::Issue {
                    outcome,
                    result_fingerprint,
                    ..
                },
                Node::Issue { .. },
            ) => {
                if result_fingerprint.len() != 64
                    || !result_fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err("invalid issue result fingerprint".into());
                }
                outcome.as_str().into()
            }
            (Self::Agent { outcome }, Node::Agent { .. }) => outcome.clone(),
            (Self::Human { choice }, Node::Human { .. }) => choice.clone(),
            (Self::Command { exit }, Node::Command { .. }) => {
                crate::decisions::command_outcome(exit.map_or(
                    crate::decisions::CommandResult::LaunchError,
                    crate::decisions::CommandResult::Exited,
                ))
                .into()
            }
            (Self::CommandSignaled { signal, .. }, Node::Command { .. }) => {
                crate::decisions::command_outcome(crate::decisions::CommandResult::Signaled(
                    *signal,
                ))
                .into()
            }
            _ => return Err("completion kind does not match its node".into()),
        };
        if !node.outcomes().contains(&outcome.as_str()) {
            return Err("undeclared completion outcome".into());
        }
        Ok(outcome)
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VisitStatus {
    Intent,
    Running,
    Suspended,
    Completed,
    Abandoned,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Visit {
    pub id: VisitId,
    pub ordinal: u64,
    pub token: TokenId,
    pub node: String,
    pub context: VisitContext,
    pub ancestry: Vec<RoundId>,
    pub lineage: Vec<Branch>,
    pub operation: Option<OperationId>,
    pub question: Option<QuestionId>,
    pub session: Option<SessionId>,
    pub status: VisitStatus,
    /// True only after attributable evidence that the external operation started.
    pub started: bool,
    pub completion: Option<Completion>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: QuestionId,
    pub visit: VisitId,
    pub question: String,
    pub choices: BTreeMap<String, String>,
    pub answer: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionBinding {
    pub task: TaskId,
    pub agent: String,
    pub lineage: Vec<Branch>,
    pub session: SessionId,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Phase {
    Running,
    Waiting,
    Stopping,
    Paused,
    Reconciling,
    ReconciliationRequired,
    Completed { result: TerminalResult },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub consumed: Duration,
    /// Effective pause accounting survives temporary reconciliation phases.
    pub clock_paused: bool,
    pub exhausted: bool,
    pub handler_started: bool,
    pub handler_context: Option<VisitContext>,
    pub unmeasured_tail: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunState {
    pub revision: u64,
    pub epoch: u64,
    pub next_sequence: u64,
    pub phase: Phase,
    pub tokens: BTreeMap<TokenId, Token>,
    pub visits: BTreeMap<VisitId, Visit>,
    pub rounds: BTreeMap<RoundId, Round>,
    pub questions: BTreeMap<QuestionId, Question>,
    pub counters: Vec<CounterRecord>,
    pub sessions: Vec<SessionBinding>,
    pub runtime: Runtime,
    pub administrative_hold: bool,
    pub pause_reason: Option<String>,
    pub clean_checkpoint: bool,
    pub scheduling_cursor: Option<TokenId>,
    pub uncertain: BTreeMap<OperationId, String>,
}
impl RunState {
    pub fn initial(header: &FrozenRun) -> Result<Self> {
        header.validate()?;
        let token = Token {
            id: TokenId::new("token-1")?,
            node: header.graph().entry.clone(),
            context: VisitContext {
                proposal: header.proposal.clone(),
                task: None,
            },
            ancestry: vec![],
            lineage: vec![],
            position: TokenPosition::Ready,
        };
        Ok(Self {
            revision: 0,
            epoch: 0,
            next_sequence: 2,
            phase: Phase::Running,
            tokens: BTreeMap::from([(token.id.clone(), token)]),
            visits: BTreeMap::new(),
            rounds: BTreeMap::new(),
            questions: BTreeMap::new(),
            counters: vec![],
            sessions: vec![],
            runtime: Runtime::default(),
            administrative_hold: false,
            pause_reason: None,
            clean_checkpoint: true,
            scheduling_cursor: None,
            uncertain: BTreeMap::new(),
        })
    }
    pub fn allocate(&mut self, prefix: &str) -> Result<(String, u64)> {
        let ordinal = self.next_sequence;
        self.next_sequence = ordinal
            .checked_add(1)
            .ok_or("identity sequence exhausted")?;
        Ok((format!("{prefix}-{ordinal}"), ordinal))
    }
    pub fn validate(&self, header: &FrozenRun) -> Result<()> {
        let graph = &header
            .factory
            .workflows
            .get(&header.workflow)
            .ok_or("unknown selected workflow")?
            .graph;
        let regions = branch_regions(graph);
        if matches!(self.phase, Phase::Paused) && !self.runtime.clock_paused
            || matches!(self.phase, Phase::Running | Phase::Waiting) && self.runtime.clock_paused
        {
            return Err("clock pause mode conflicts with the execution phase".into());
        }
        if self.runtime.clock_paused
            && (!self.uncertain.is_empty()
                || self.visits.values().any(|v| {
                    v.operation.is_some()
                        && v.completion.is_none()
                        && v.status == VisitStatus::Running
                }))
        {
            return Err("effective pause conflicts with unresolved active work".into());
        }
        if self.tokens.is_empty()
            && !matches!(self.phase, Phase::Completed { .. })
            && !(self.phase == Phase::Paused && self.runtime.exhausted)
        {
            return Err("nonterminal run has no frontier".into());
        }
        let mut max = 0;
        let mut check_id = |text: &str, prefix: &str| -> Result<()> {
            let n: u64 = text
                .strip_prefix(prefix)
                .and_then(|s| s.strip_prefix('-'))
                .ok_or("invalid internal identity")?
                .parse()
                .map_err(|_| "invalid identity sequence")?;
            if n == 0 {
                return Err("zero identity sequence".into());
            }
            max = max.max(n);
            Ok(())
        };
        if let Some(cursor) = &self.scheduling_cursor {
            check_id(cursor.as_str(), "token")?;
        }
        if !self.tokens.is_empty()
            && self
                .tokens
                .values()
                .filter(|t| t.ancestry.is_empty())
                .count()
                != 1
        {
            return Err("run must have exactly one root token".into());
        }
        for (operation, reason) in &self.uncertain {
            if reason.trim().is_empty()
                || !self
                    .visits
                    .values()
                    .any(|v| v.operation.as_ref() == Some(operation))
            {
                return Err("uncertainty does not identify an unfinished operation".into());
            }
        }
        if !self.uncertain.is_empty()
            && !matches!(
                self.phase,
                Phase::Stopping | Phase::Reconciling | Phase::ReconciliationRequired
            )
        {
            return Err("uncertain work cannot advance normally".into());
        }
        for (id, token) in &self.tokens {
            check_id(id.as_str(), "token")?;
            if id != &token.id
                || token.context.proposal != header.proposal
                || graph.node(&token.node).is_none()
            {
                return Err("inconsistent token".into());
            }
            for round in &token.ancestry {
                if !self.rounds.contains_key(round) {
                    return Err("missing token round".into());
                }
            }
            if token.ancestry.len() != token.lineage.len() {
                return Err("token lineage/ancestry mismatch".into());
            }
            for (round_id, branch) in token.ancestry.iter().zip(&token.lineage) {
                let round = &self.rounds[round_id];
                if round.fork != branch.fork
                    || !regions.get(branch).is_some_and(|nodes| {
                        nodes.contains(&token.node) || round.join == token.node
                    })
                {
                    return Err("token escaped its owning branch".into());
                }
            }
            for (branch, nodes) in &regions {
                if nodes.contains(&token.node) && !token.lineage.contains(branch) {
                    return Err("token bypasses an owning fork".into());
                }
            }
            if let Some(Node::Join { fork, .. }) = graph.node(&token.node)
                && token
                    .ancestry
                    .last()
                    .is_none_or(|r| self.rounds[r].fork != *fork)
            {
                return Err("join token lacks its active owning round".into());
            }
            match &token.position {
                TokenPosition::Visiting { visit } => {
                    let v = self.visits.get(visit).ok_or("missing active visit")?;
                    if v.token != *id || v.node != token.node || v.context != token.context {
                        return Err("visit/token mismatch".into());
                    }
                }
                TokenPosition::WaitingRound { round } => {
                    if self.rounds.get(round).is_none_or(|r| r.parent != *id) {
                        return Err("missing owned round".into());
                    }
                }
                TokenPosition::Arrived => {
                    if token
                        .ancestry
                        .last()
                        .is_none_or(|r| self.rounds[r].join != token.node)
                    {
                        return Err("arrival is not at its owning join".into());
                    }
                }
                TokenPosition::Blocked { outcome } => {
                    crate::decisions::resolve_outcome(graph, &token.node, Some(outcome))?;
                    let route = graph
                        .routes
                        .iter()
                        .find(|r| r.source == token.node && r.outcome == *outcome)
                        .ok_or("blocked route missing")?;
                    let max = route
                        .max_traversals
                        .ok_or("uncapped route cannot be exhausted")?;
                    let scope = route.limit_scope.unwrap_or(
                        graph
                            .node(&token.node)
                            .ok_or("blocked node missing")?
                            .context(),
                    );
                    let identity = match scope {
                        Context::Proposal => header.proposal.as_str(),
                        Context::Task => token
                            .context
                            .task
                            .as_ref()
                            .ok_or("blocked route lacks task context")?
                            .as_str(),
                    };
                    if route.on_limit.is_some()
                        || !self.counters.iter().any(|c| {
                            c.run == header.run.as_str()
                                && c.workflow == graph.id
                                && c.source == token.node
                                && c.outcome == *outcome
                                && c.scope == scope
                                && c.identity == identity
                                && c.count == max
                        })
                    {
                        return Err(
                            "blocked route does not have a matching exhausted allowance".into()
                        );
                    }
                }
                _ => {}
            }
        }
        let mut operations = BTreeSet::new();
        let mut active_sessions = BTreeSet::new();
        for (id, visit) in &self.visits {
            check_id(id.as_str(), "visit")?;
            if id != &visit.id
                || visit.ordinal == 0
                || visit.id.as_str() != format!("visit-{}", visit.ordinal)
                || visit.context.proposal != header.proposal
            {
                return Err("invalid visit identity/context".into());
            }
            let node = graph.node(&visit.node).ok_or("unknown visit node")?;
            let token = self.tokens.get(&visit.token).ok_or("missing visit token")?;
            if token.position != (TokenPosition::Visiting { visit: id.clone() })
                || token.context != visit.context
                || token.ancestry != visit.ancestry
                || token.lineage != visit.lineage
            {
                return Err("orphan or inconsistent visit".into());
            }
            if node.context() == Context::Task && visit.context.task.is_none() {
                return Err("task visit missing task context".into());
            }
            if let Some(op) = &visit.operation {
                check_id(op.as_str(), "operation")?;
                if !operations.insert(op) {
                    return Err("duplicate operation identity".into());
                }
                if visit.status == VisitStatus::Running && !visit.started
                    || visit.status == VisitStatus::Intent && visit.started
                {
                    return Err("inconsistent operation start evidence".into());
                }
            }
            if let Some(q) = &visit.question {
                check_id(q.as_str(), "question")?;
            }
            if let Some(s) = &visit.session {
                check_id(s.as_str(), "session")?;
                if visit.status != VisitStatus::Completed && !active_sessions.insert(s) {
                    return Err("concurrent visits share a mutable session".into());
                }
            }
            match node {
                Node::Agent { .. } => {
                    if visit.operation.is_none()
                        || visit.session.is_none()
                        || visit.question.is_some()
                    {
                        return Err("agent operation/session mismatch".into());
                    }
                }
                Node::Command { .. } | Node::Issue { .. } => {
                    if visit.operation.is_none()
                        || visit.session.is_some()
                        || visit.question.is_some()
                    {
                        return Err("command/issue operation mismatch".into());
                    }
                }
                Node::Human { .. } => {
                    if visit.question.is_none()
                        || visit.operation.is_some()
                        || visit.session.is_some()
                    {
                        return Err("human question mismatch".into());
                    }
                }
                _ => return Err("structural node cannot be an active dispatch visit".into()),
            }
            if (visit.status == VisitStatus::Completed) != visit.completion.is_some() {
                return Err("completion/status mismatch".into());
            }
            if let Some(completion) = &visit.completion {
                completion.outcome(node)?;
            }
        }
        for (id, round) in &self.rounds {
            check_id(id.as_str(), "round")?;
            check_id(round.fork_visit.as_str(), "visit")?;
            let Some(Node::Fork { branches, join, .. }) = graph.node(&round.fork) else {
                return Err("unknown round fork".into());
            };
            if id != &round.id
                || join != &round.join
                || round.children.keys().cloned().collect::<BTreeSet<_>>()
                    != branches.iter().cloned().collect()
            {
                return Err("round definition mismatch".into());
            }
            if self
                .tokens
                .get(&round.parent)
                .is_none_or(|t| t.position != (TokenPosition::WaitingRound { round: id.clone() }))
            {
                return Err("invalid round parent".into());
            }
            if round.children.values().collect::<BTreeSet<_>>().len() != round.children.len() {
                return Err("duplicate branch token".into());
            }
            if !round.abandoned && round.arrived.len() == round.children.len() {
                return Err("completed round must release its continuation atomically".into());
            }
            let parent = &self.tokens[&round.parent];
            if parent.node != round.fork {
                return Err("round parent is not at its fork".into());
            }
            let mut ancestry = parent.ancestry.clone();
            ancestry.push(id.clone());
            for (branch, child) in &round.children {
                let token = self.tokens.get(child).ok_or("missing round child")?;
                let mut lineage = parent.lineage.clone();
                lineage.push(Branch {
                    fork: round.fork.clone(),
                    entry: branch.clone(),
                });
                if token.ancestry != ancestry || token.lineage != lineage {
                    return Err("invalid child ancestry".into());
                }
                if round.arrived.contains(child) != (token.position == TokenPosition::Arrived) {
                    return Err("arrival/token mismatch".into());
                }
            }
            if !round
                .arrived
                .is_subset(&round.children.values().cloned().collect())
            {
                return Err("foreign round arrival".into());
            }
        }
        for (id, q) in &self.questions {
            check_id(id.as_str(), "question")?;
            let visit = self.visits.get(&q.visit).ok_or("question without visit")?;
            let Some(Node::Human {
                question, choices, ..
            }) = graph.node(&visit.node)
            else {
                return Err("question on nonhuman node".into());
            };
            if id != &q.id
                || visit.question.as_ref() != Some(id)
                || question != &q.question
                || choices != &q.choices
            {
                return Err("question definition mismatch".into());
            }
            let answer = visit.completion.as_ref().and_then(|c| {
                if let Completion::Human { choice } = c {
                    Some(choice)
                } else {
                    None
                }
            });
            if answer != q.answer.as_ref() {
                return Err("question answer mismatch".into());
            }
        }
        if self
            .visits
            .values()
            .filter_map(|v| v.question.as_ref())
            .any(|q| !self.questions.contains_key(q))
        {
            return Err("missing question".into());
        }
        let mut session_keys = BTreeSet::new();
        let mut session_ids = BTreeSet::new();
        for binding in &self.sessions {
            check_id(binding.session.as_str(), "session")?;
            if !header.factory.agents.contains_key(&binding.agent)
                || !session_keys.insert((&binding.task, &binding.agent, &binding.lineage))
                || !session_ids.insert(&binding.session)
            {
                return Err("invalid or duplicate session binding".into());
            }
        }
        if self.next_sequence <= max {
            return Err("identity allocator would reuse a committed identity".into());
        }
        TraversalCounts::restore(&self.counters, [header.graph()])?;
        if self.counters.iter().any(|c| {
            c.run != header.run.as_str()
                || (c.scope == Context::Proposal && c.identity != header.proposal.as_str())
        }) {
            return Err("foreign counter identity".into());
        }
        if self
            .runtime
            .handler_context
            .as_ref()
            .is_some_and(|c| c.proposal != header.proposal)
            || self.runtime.exhausted
                && graph.on_runtime_limit.is_some()
                && self.runtime.handler_context.is_none()
        {
            return Err("missing or foreign runtime-handler context".into());
        }
        match (self.runtime.exhausted, graph.max_runtime_seconds) {
            (true, None) => return Err("runtime cannot exhaust without a budget".into()),
            (false, max)
                if self.runtime.handler_context.is_some()
                    || max.is_some_and(|max| self.runtime.consumed >= Duration::from_secs(max)) =>
            {
                return Err("inconsistent runtime exhaustion state".into());
            }
            _ => {}
        }
        if self.runtime.handler_started
            && (!self.runtime.exhausted || graph.on_runtime_limit.is_none())
        {
            return Err("invalid runtime handler state".into());
        }
        if matches!(self.phase, Phase::Completed { .. })
            && (!self.tokens.is_empty()
                || !self.visits.is_empty()
                || !self.rounds.is_empty()
                || !self.questions.is_empty())
        {
            return Err("completed run has an active frontier".into());
        }
        if matches!(self.phase, Phase::Paused)
            && self.visits.values().any(|v| {
                matches!(v.status, VisitStatus::Intent | VisitStatus::Running)
                    && v.operation.is_some()
            })
        {
            return Err("pause contains unconfirmed active operations".into());
        }
        Ok(())
    }
}
