//! Side-effect-free decisions over supplied facts, not an execution engine.
use crate::model::{Context, Node, TerminalResult, Workflow};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Next(String),
    Pending,
    Paused(String),
    Complete(TerminalResult),
}
#[derive(Debug, Clone, Copy)]
pub enum CommandResult {
    Exited(i32),
    LaunchError,
}
pub fn command_outcome(result: CommandResult) -> &'static str {
    match result {
        CommandResult::Exited(0) => "exited_zero",
        CommandResult::Exited(_) => "exited_nonzero",
        CommandResult::LaunchError => "launch_error",
    }
}
pub fn resolve_outcome(
    graph: &Workflow,
    node_id: &str,
    outcome: Option<&str>,
) -> std::result::Result<Decision, String> {
    let node = graph
        .node(node_id)
        .ok_or_else(|| format!("unknown node {node_id}"))?;
    if let Node::Terminal { result, .. } = node {
        return if outcome.is_none() {
            Ok(Decision::Complete(*result))
        } else {
            Err("terminal nodes do not accept outcomes".into())
        };
    }
    if matches!(node, Node::Human { .. }) && outcome.is_none() {
        return Ok(Decision::Pending);
    }
    if !node.executable() {
        return Err("structural controls do not accept completed outcomes".into());
    }
    let outcome = outcome.ok_or_else(|| format!("missing completed outcome for {node_id}"))?;
    if !node.outcomes().contains(&outcome) {
        return Err(format!("undeclared outcome {outcome:?} for {node_id}"));
    }
    let route = graph
        .routes
        .iter()
        .find(|r| r.source == node_id && r.outcome == outcome)
        .ok_or_else(|| format!("missing route for {node_id}.{outcome}"))?;
    Ok(Decision::Next(route.target.clone()))
}

#[derive(Debug, Clone)]
pub struct ExecutionContext<'a> {
    pub run: &'a str,
    pub proposal: &'a str,
    pub task: Option<&'a str>,
}
type CounterKey = (String, String, String, String, Context, String);
#[derive(Debug, Default)]
pub struct TraversalCounts {
    values: BTreeMap<CounterKey, u64>,
}
impl TraversalCounts {
    pub fn take(
        &mut self,
        graph: &Workflow,
        node_id: &str,
        outcome: Option<&str>,
        context: &ExecutionContext<'_>,
    ) -> std::result::Result<Decision, String> {
        let decision = resolve_outcome(graph, node_id, outcome)?;
        if !matches!(decision, Decision::Next(_)) {
            return Ok(decision);
        }
        let route = graph
            .routes
            .iter()
            .find(|r| r.source == node_id && Some(r.outcome.as_str()) == outcome)
            .ok_or("missing route")?;
        let Some(max) = route.max_traversals else {
            return Ok(decision);
        };
        let scope = route
            .limit_scope
            .unwrap_or(graph.node(node_id).ok_or("missing node")?.context());
        let identity = match scope {
            Context::Proposal => context.proposal,
            Context::Task => context
                .task
                .ok_or("task-scoped counter requires a task identity")?,
        };
        if identity.is_empty() || context.run.is_empty() {
            return Err("scope and run identities must not be empty".into());
        }
        let key = (
            context.run.into(),
            graph.id.clone(),
            node_id.into(),
            route.outcome.clone(),
            scope,
            identity.into(),
        );
        let count = self.values.entry(key).or_default();
        if *count >= max {
            return Ok(route.on_limit.as_ref().map_or_else(
                || {
                    Decision::Paused(format!(
                        "pathway {node_id}.{} exhausted its {max} traversals",
                        route.outcome
                    ))
                },
                |id| Decision::Next(id.clone()),
            ));
        }
        *count = count.checked_add(1).ok_or("traversal count overflow")?;
        Ok(decision)
    }
}

/// A branch is complete only when its receipt names the current parallel round.
pub fn join_decision(
    graph: &Workflow,
    join_id: &str,
    round: &str,
    completed: &BTreeMap<String, String>,
) -> std::result::Result<Decision, String> {
    if round.is_empty() {
        return Err("parallel-round identity must not be empty".into());
    }
    let Some(Node::Join { fork, next, .. }) = graph.node(join_id) else {
        return Err("not a join".into());
    };
    let Some(Node::Fork { branches, join, .. }) = graph.node(fork) else {
        return Err("missing owning fork".into());
    };
    if join != join_id {
        return Err("mismatched join".into());
    }
    if completed.keys().any(|b| !branches.contains(b)) {
        return Err("receipt names an unlaunched branch".into());
    }
    if branches
        .iter()
        .all(|branch| completed.get(branch).is_some_and(|r| r == round))
    {
        Ok(Decision::Next(next.clone()))
    } else {
        Ok(Decision::Pending)
    }
}
