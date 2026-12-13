//! Candidate transitions only. The coordinator commits a mutation before releasing effects.
use super::{ports::*, records::*};
use crate::run_store::Archive;
use crate::{
    decisions::{Decision, ExecutionContext, TraversalCounts},
    model::{Context, Node, SessionPolicy, Skill},
};
use std::{collections::BTreeMap, sync::Arc};

pub(super) struct Mutation {
    pub state: RunState,
    pub archive: Archive,
    pub dispatch: Option<DispatchRequest>,
}
impl Mutation {
    fn new(state: &RunState) -> Self {
        Self {
            state: state.clone(),
            archive: Archive::default(),
            dispatch: None,
        }
    }
}
pub(super) fn can_advance(state: &RunState) -> bool {
    matches!(state.phase, Phase::Running | Phase::Waiting)
        && !state.administrative_hold
        && state.uncertain.is_empty()
        && (!state.runtime.exhausted || state.runtime.handler_started)
}
pub(super) fn fresh_visit(state: &mut RunState, token: &Token) -> Result<Visit> {
    let (id, ordinal) = state.allocate("visit")?;
    Ok(Visit {
        id: VisitId::new(id)?,
        ordinal,
        token: token.id.clone(),
        node: token.node.clone(),
        context: token.context.clone(),
        ancestry: token.ancestry.clone(),
        lineage: token.lineage.clone(),
        operation: None,
        question: None,
        session: None,
        status: VisitStatus::Completed,
        started: false,
        completion: None,
    })
}
pub(super) fn request(
    header: &FrozenRun,
    state: &RunState,
    visit: &Visit,
    skills: &BTreeMap<String, Arc<Skill>>,
) -> Result<DispatchRequest> {
    let kind = match header
        .graph()
        .node(&visit.node)
        .ok_or("missing dispatch node")?
    {
        Node::Agent {
            agent,
            session,
            outcomes,
            ..
        } => {
            let definition = header
                .factory
                .agents
                .get(agent)
                .ok_or("missing dispatch agent")?;
            let selected = definition
                .skills
                .iter()
                .map(|name| {
                    Ok((
                        name.clone(),
                        skills.get(name).ok_or("missing selected skill")?.clone(),
                    ))
                })
                .collect::<Result<_>>()?;
            RequestKind::Agent {
                agent: agent.clone(),
                harness: definition.harness.clone(),
                instructions: definition.instructions.clone(),
                outcomes: outcomes.clone(),
                skills: selected,
                policy: *session,
                session: visit.session.clone().ok_or("missing session identity")?,
            }
        }
        Node::Command { argv, .. } => RequestKind::Command { argv: argv.clone() },
        _ => return Err("only agents and commands have dispatch requests".into()),
    };
    Ok(DispatchRequest {
        key: OperationKey {
            run: header.run.clone(),
            operation: visit
                .operation
                .clone()
                .ok_or("missing operation identity")?,
        },
        visit: visit.id.clone(),
        epoch: state.epoch,
        node: visit.node.clone(),
        context: visit.context.clone(),
        lineage: visit.lineage.clone(),
        kind,
    })
}
pub(super) fn activate(
    header: &FrozenRun,
    current: &RunState,
    id: &TokenId,
    task: Option<TaskId>,
    skills: &BTreeMap<String, Arc<Skill>>,
) -> Result<Option<Mutation>> {
    let mut mutation = Mutation::new(current);
    let state = &mut mutation.state;
    let mut token = state
        .tokens
        .get(id)
        .ok_or("unknown activation token")?
        .clone();
    if !matches!(
        token.position,
        TokenPosition::Ready | TokenPosition::NeedsContext
    ) {
        return Err("token is not ready".into());
    }
    let node = header
        .graph()
        .node(&token.node)
        .ok_or("unknown activation node")?;
    if node.context() == Context::Task {
        if task.is_none() {
            if token.position == TokenPosition::NeedsContext {
                return Ok(None);
            }
            token.position = TokenPosition::NeedsContext;
            state.tokens.insert(id.clone(), token);
            return Ok(Some(mutation));
        }
        token.context.task = task;
    }
    state.scheduling_cursor = Some(id.clone());
    let mut visit = fresh_visit(state, &token)?;
    match node {
        Node::Issue { .. } => {
            return Err("issue dispatch requires the version-2 journal and issue executor".into());
        }
        Node::Terminal { result, .. } => {
            if !token.ancestry.is_empty()
                || state.tokens.len() != 1
                || !state.visits.is_empty()
                || !state.rounds.is_empty()
            {
                return Err("terminal reached before normal joins completed".into());
            }
            state.tokens.clear();
            state.phase = Phase::Completed { result: *result };
            state.clean_checkpoint = true;
            mutation.archive.visits.push(visit);
        }
        Node::Fork {
            id: fork,
            branches,
            join,
        } => {
            let (r, _) = state.allocate("round")?;
            let r = RoundId::new(r)?;
            let mut children = BTreeMap::new();
            for entry in branches {
                let (child, _) = state.allocate("token")?;
                let child = TokenId::new(child)?;
                let mut ancestry = token.ancestry.clone();
                ancestry.push(r.clone());
                let mut lineage = token.lineage.clone();
                lineage.push(Branch {
                    fork: fork.clone(),
                    entry: entry.clone(),
                });
                state.tokens.insert(
                    child.clone(),
                    Token {
                        id: child.clone(),
                        node: entry.clone(),
                        context: token.context.clone(),
                        ancestry,
                        lineage,
                        position: TokenPosition::Ready,
                    },
                );
                children.insert(entry.clone(), child);
            }
            state.rounds.insert(
                r.clone(),
                Round {
                    id: r.clone(),
                    fork_visit: visit.id.clone(),
                    fork: fork.clone(),
                    join: join.clone(),
                    parent: id.clone(),
                    children,
                    arrived: Default::default(),
                    abandoned: false,
                },
            );
            token.position = TokenPosition::WaitingRound { round: r };
            state.tokens.insert(id.clone(), token);
            mutation.archive.visits.push(visit);
        }
        Node::Join { fork, next, .. } => {
            let r = token.ancestry.last().ok_or("join without a round")?.clone();
            let round = state.rounds.get_mut(&r).ok_or("join round missing")?;
            if round.fork != *fork
                || round.join != token.node
                || round.abandoned
                || !round.children.values().any(|child| child == id)
            {
                return Err("foreign or abandoned join arrival".into());
            }
            if !round.arrived.insert(id.clone()) {
                return Err("duplicate structural join activation".into());
            }
            token.position = TokenPosition::Arrived;
            state.tokens.insert(id.clone(), token);
            if round.arrived.len() == round.children.len() {
                let round = state.rounds.remove(&r).ok_or("missing released round")?;
                for child in round.children.values() {
                    state.tokens.remove(child);
                }
                let parent = state
                    .tokens
                    .get_mut(&round.parent)
                    .ok_or("missing round parent")?;
                parent.node = next.clone();
                parent.position = TokenPosition::Ready;
                mutation.archive.rounds.push(round);
            }
            mutation.archive.visits.push(visit);
        }
        Node::Human {
            question, choices, ..
        } => {
            let (q, _) = state.allocate("question")?;
            let q = QuestionId::new(q)?;
            visit.question = Some(q.clone());
            visit.status = VisitStatus::Running;
            state.questions.insert(
                q.clone(),
                Question {
                    id: q,
                    visit: visit.id.clone(),
                    question: question.clone(),
                    choices: choices.clone(),
                    answer: None,
                },
            );
            token.position = TokenPosition::Visiting {
                visit: visit.id.clone(),
            };
            state.tokens.insert(id.clone(), token);
            state.visits.insert(visit.id.clone(), visit);
        }
        Node::Agent { agent, session, .. } => {
            let (op, _) = state.allocate("operation")?;
            visit.operation = Some(OperationId::new(op)?);
            visit.status = VisitStatus::Intent;
            let reusable = if *session == SessionPolicy::ReuseTask {
                let task = token
                    .context
                    .task
                    .as_ref()
                    .ok_or("reuse_task without task context")?;
                state
                    .sessions
                    .iter()
                    .find(|s| s.task == *task && s.agent == *agent && s.lineage == token.lineage)
                    .map(|s| s.session.clone())
            } else {
                None
            };
            visit.session = Some(match reusable {
                Some(session) => session,
                None => {
                    let (s, _) = state.allocate("session")?;
                    let s = SessionId::new(s)?;
                    if *session == SessionPolicy::ReuseTask {
                        state.sessions.push(SessionBinding {
                            task: token.context.task.clone().ok_or("missing task")?,
                            agent: agent.clone(),
                            lineage: token.lineage.clone(),
                            session: s.clone(),
                        });
                    }
                    s
                }
            });
            token.position = TokenPosition::Visiting {
                visit: visit.id.clone(),
            };
            state.tokens.insert(id.clone(), token);
            mutation.dispatch = Some(request(header, state, &visit, skills)?);
            state.visits.insert(visit.id.clone(), visit);
        }
        Node::Command { .. } => {
            let (op, _) = state.allocate("operation")?;
            visit.operation = Some(OperationId::new(op)?);
            visit.status = VisitStatus::Intent;
            token.position = TokenPosition::Visiting {
                visit: visit.id.clone(),
            };
            state.tokens.insert(id.clone(), token);
            mutation.dispatch = Some(request(header, state, &visit, skills)?);
            state.visits.insert(visit.id.clone(), visit);
        }
    }
    if !matches!(state.phase, Phase::Completed { .. }) {
        state.clean_checkpoint = false;
    }
    Ok(Some(mutation))
}
pub(super) fn complete(
    header: &FrozenRun,
    current: &RunState,
    id: &VisitId,
    completion: Completion,
) -> Result<Option<Mutation>> {
    let visit = current
        .visits
        .get(id)
        .ok_or("unknown active completion visit")?;
    completion.outcome(
        header
            .graph()
            .node(&visit.node)
            .ok_or("unknown completion node")?,
    )?;
    if let Some(old) = &visit.completion {
        return if old == &completion {
            Ok(None)
        } else {
            Err("conflicting completion".into())
        };
    }
    if visit.status == VisitStatus::Abandoned {
        return Err("completion belongs to abandoned work".into());
    }
    let mut mutation = Mutation::new(current);
    let v = mutation
        .state
        .visits
        .get_mut(id)
        .ok_or("missing completion visit")?;
    v.completion = Some(completion.clone());
    v.status = VisitStatus::Completed;
    if let Some(op) = &v.operation {
        v.started = match &completion {
            Completion::Issue {
                external_started, ..
            } => *external_started,
            _ => true,
        };
        mutation.state.uncertain.remove(op);
    }
    if let Some(q) = &v.question {
        let Completion::Human { choice } = completion else {
            return Err("question completion kind mismatch".into());
        };
        mutation
            .state
            .questions
            .get_mut(q)
            .ok_or("missing pending question")?
            .answer = Some(choice);
    }
    if can_advance(&mutation.state) {
        advance(header, &mut mutation, id)?;
    }
    Ok(Some(mutation))
}
pub(super) fn advance_pending(
    header: &FrozenRun,
    state: &RunState,
    id: &VisitId,
) -> Result<Mutation> {
    let mut mutation = Mutation::new(state);
    advance(header, &mut mutation, id)?;
    Ok(mutation)
}
fn advance(header: &FrozenRun, mutation: &mut Mutation, id: &VisitId) -> Result<()> {
    let state = &mut mutation.state;
    let visit = state.visits.get(id).ok_or("missing pending visit")?.clone();
    let outcome = visit
        .completion
        .as_ref()
        .ok_or("visit has no completion")?
        .outcome(
            header
                .graph()
                .node(&visit.node)
                .ok_or("missing visit node")?,
        )?;
    let mut counts = TraversalCounts::restore(&state.counters, [header.graph()])?;
    let decision = counts.take(
        header.graph(),
        &visit.node,
        Some(&outcome),
        &ExecutionContext {
            run: header.run.as_str(),
            proposal: header.proposal.as_str(),
            task: visit.context.task.as_ref().map(TaskId::as_str),
        },
    )?;
    state.counters = counts.records();
    let token = state
        .tokens
        .get_mut(&visit.token)
        .ok_or("missing completed token")?;
    match decision {
        Decision::Next(target) => {
            token.node = target;
            token.position = TokenPosition::Ready;
        }
        Decision::Paused(reason) => {
            token.position = TokenPosition::Blocked { outcome };
            state.phase = Phase::Stopping;
            state.pause_reason = Some(reason);
        }
        _ => return Err("unexpected executable transition decision".into()),
    }
    if let Some(question) = &visit.question {
        mutation.archive.questions.push(
            state
                .questions
                .remove(question)
                .ok_or("missing answered question")?,
        );
    }
    state.visits.remove(id);
    mutation.archive.visits.push(visit);
    state.clean_checkpoint = false;
    Ok(())
}
pub(super) fn retry_blocked(
    header: &FrozenRun,
    state: &RunState,
    id: &TokenId,
) -> Result<Mutation> {
    let mut mutation = Mutation::new(state);
    let token = mutation
        .state
        .tokens
        .get_mut(id)
        .ok_or("missing blocked token")?;
    let TokenPosition::Blocked { outcome } = &token.position else {
        return Err("not a blocked route".into());
    };
    let mut counts = TraversalCounts::restore(&mutation.state.counters, [header.graph()])?;
    match counts.take(
        header.graph(),
        &token.node,
        Some(outcome),
        &ExecutionContext {
            run: header.run.as_str(),
            proposal: header.proposal.as_str(),
            task: token.context.task.as_ref().map(TaskId::as_str),
        },
    )? {
        Decision::Paused(reason) => {
            mutation.state.phase = Phase::Stopping;
            mutation.state.pause_reason = Some(reason);
        }
        Decision::Next(node) => {
            token.node = node;
            token.position = TokenPosition::Ready;
            mutation.state.counters = counts.records();
        }
        _ => return Err("invalid blocked-route decision".into()),
    }
    Ok(mutation)
}
