use crate::{
    diagnostic::{Diagnostic, Diagnostics, Result},
    model::{Agent, Context, Limits, Node, SessionPolicy, Workflow},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Edges = BTreeMap<String, BTreeSet<String>>;
fn reachable(
    starts: impl IntoIterator<Item = String>,
    edges: &Edges,
    stop: Option<&str>,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<_> = starts.into_iter().collect();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) || stop == Some(id.as_str()) {
            continue;
        }
        if let Some(next) = edges.get(&id) {
            queue.extend(next.iter().cloned());
        }
    }
    seen
}

/// Check a workflow in its versioned factory scope, without contacting any integration.
pub fn validate_workflow_in_factory(
    graph: Workflow,
    source: &str,
    agents: &BTreeMap<String, Agent>,
    version: u32,
    trackers: &BTreeMap<String, crate::issues::TrackerConnection>,
    limits: &Limits,
) -> Result<Workflow> {
    use crate::issues::{IssueArguments, IssueTarget};
    let mut errors = Vec::new();
    if let Err(message) =
        crate::triggers::validate_triggers(&graph.triggers, version, graph.backlog, trackers)
    {
        errors.push(Diagnostic::new(
            source,
            format!("workflow.{}.triggers", graph.id),
            message,
        ));
    }
    for node in &graph.nodes {
        let Node::Issue {
            id,
            tracker,
            operation,
            target,
            arguments,
            request_file,
            ..
        } = node
        else {
            continue;
        };
        let location = format!("workflow.{}.nodes.{id}", graph.id);
        if !matches!(version, 2 | 3) {
            errors.push(Diagnostic::new(
                source,
                location,
                "issue operations require schema_version = 2",
            ));
            continue;
        }
        if matches!(target, Some(IssueTarget::Starting(_))) {
            if version != 3 || tracker != crate::issues::STARTING_CONNECTION {
                errors.push(Diagnostic::new(source, location, "starting-issue selection requires schema_version = 3 and its explicit source connection"));
            }
            continue;
        }
        let Some(connection) = trackers.get(tracker) else {
            errors.push(Diagnostic::new(
                source,
                location,
                format!("unknown issue tracker connection {tracker}"),
            ));
            continue;
        };
        if let Some(IssueTarget::Literal(reference)) = target {
            match connection.scope() {
                Ok(scope)
                    if scope == reference.scope && connection.provider() == reference.provider => {}
                _ => errors.push(Diagnostic::new(
                    source,
                    location.clone(),
                    "issue target does not match the connection provider/scope",
                )),
            }
        }
        if request_file.is_none()
            && let Ok(args) =
                IssueArguments::decode(*operation, arguments.clone().unwrap_or_default())
        {
            let related = match &args {
                IssueArguments::RelationAdd { other, .. } => Some(other),
                IssueArguments::List(query) => query.parent.as_ref(),
                _ => None,
            };
            if related.is_some_and(|r| r.provider != connection.provider()) {
                errors.push(Diagnostic::new(
                    source,
                    location,
                    "related reference belongs to another provider",
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(Diagnostics(errors));
    }
    validate_workflow(graph, source, agents, limits)
}

/// Check and normalize a graph without acquiring a task or launching a node.
pub fn validate_workflow(
    mut graph: Workflow,
    source: &str,
    agents: &BTreeMap<String, Agent>,
    limits: &Limits,
) -> Result<Workflow> {
    let mut errors = Vec::new();
    let mut issue = |location: String, message: String| {
        errors.push(Diagnostic::new(
            source,
            format!("workflow.{}.{}", graph.id, location),
            message,
        ))
    };
    if graph.id.trim().is_empty() {
        issue("id".into(), "must not be empty".into());
    }
    if graph.nodes.is_empty()
        || graph.nodes.len() > limits.nodes
        || graph.routes.len() > limits.routes
    {
        issue(
            "size".into(),
            "graph is empty or exceeds host node/route limits".into(),
        );
    }
    let mut nodes = BTreeMap::new();
    for node in &graph.nodes {
        let id = node.id();
        let loc = format!("nodes.{id}");
        if id.trim().is_empty() {
            issue(loc.clone(), "node id must not be empty".into());
        }
        if nodes.insert(id, node).is_some() {
            issue(loc.clone(), "duplicate node id".into());
        }
        match node {
            Node::Agent {
                agent,
                outcomes,
                context,
                session,
                ..
            } => {
                if !agents.contains_key(agent) {
                    issue(format!("{loc}.agent"), format!("unknown agent {agent}"));
                }
                if outcomes.is_empty() {
                    issue(format!("{loc}.outcomes"), "must not be empty".into());
                }
                if *session == SessionPolicy::ReuseTask && *context != Context::Task {
                    issue(
                        format!("{loc}.session"),
                        "reuse_task requires task context".into(),
                    );
                }
            }
            Node::Issue { .. } => {
                if let Err(message) = crate::issues::validate_issue_declaration(node) {
                    issue(loc.clone(), message);
                }
            }
            Node::Command { argv, .. } => {
                if argv.first().is_none_or(|s| s.trim().is_empty()) {
                    issue(
                        format!("{loc}.argv"),
                        "a nonempty executable is required".into(),
                    );
                }
            }
            Node::Human {
                question, choices, ..
            } => {
                if question.trim().is_empty()
                    || choices.is_empty()
                    || choices.values().any(|s| s.trim().is_empty())
                {
                    issue(
                        loc.clone(),
                        "human input requires a question and nonempty choice labels".into(),
                    );
                }
            }
            Node::Terminal { label, .. } => {
                if label.trim().is_empty() {
                    issue(format!("{loc}.label"), "must not be empty".into());
                }
            }
            Node::Fork { branches, .. } => {
                if branches.len() < 2
                    || branches.iter().collect::<BTreeSet<_>>().len() != branches.len()
                {
                    issue(
                        loc.clone(),
                        "fork requires at least two distinct branch entries".into(),
                    );
                }
            }
            Node::Join { .. } => {}
        }
        let outcomes = node.outcomes();
        if outcomes.iter().any(|s| s.trim().is_empty())
            || outcomes.iter().collect::<BTreeSet<_>>().len() != outcomes.len()
        {
            issue(
                format!("{loc}.outcomes"),
                "outcomes must be unique nonempty names".into(),
            );
        }
    }
    if !nodes.contains_key(graph.entry.as_str()) {
        issue("entry".into(), format!("unknown entry {}", graph.entry));
    }
    let mut routes = BTreeMap::new();
    let mut edges = Edges::new();
    for route in &mut graph.routes {
        let loc = format!("nodes.{}.routes.{}", route.source, route.outcome);
        if routes
            .insert(
                (route.source.as_str(), route.outcome.as_str()),
                route.target.as_str(),
            )
            .is_some()
        {
            issue(loc.clone(), "duplicate route".into());
        }
        if !nodes.contains_key(route.target.as_str()) {
            issue(loc.clone(), format!("unknown target {}", route.target));
        }
        match nodes.get(route.source.as_str()) {
            Some(node) if node.executable() => {
                if !node.outcomes().contains(&route.outcome.as_str()) {
                    issue(loc.clone(), "route names an undeclared outcome".into());
                }
                if route.max_traversals.is_some() {
                    route.limit_scope.get_or_insert(node.context());
                }
            }
            Some(_) => issue(
                loc.clone(),
                "structural controls and terminals do not accept outcome routes".into(),
            ),
            None => issue(loc.clone(), format!("unknown source {}", route.source)),
        }
        if route.max_traversals == Some(0) {
            issue(loc.clone(), "max_traversals must be positive".into());
        }
        if route.max_traversals.is_none()
            && (route.limit_scope.is_some() || route.on_limit.is_some())
        {
            issue(
                loc.clone(),
                "limit scope/handler requires max_traversals".into(),
            );
        }
        edges
            .entry(route.source.clone())
            .or_default()
            .insert(route.target.clone());
        if let Some(handler) = &route.on_limit {
            if !nodes.contains_key(handler.as_str()) {
                issue(loc.clone(), format!("unknown limit handler {handler}"));
            }
            edges
                .entry(route.source.clone())
                .or_default()
                .insert(handler.clone());
        }
    }
    for node in &graph.nodes {
        let loc = format!("nodes.{}", node.id());
        for outcome in node.outcomes() {
            if !routes.contains_key(&(node.id(), outcome)) {
                issue(format!("{loc}.routes.{outcome}"), "missing route".into());
            }
        }
        match node {
            Node::Fork { id, branches, join } => {
                match nodes.get(join.as_str()) {
                    Some(Node::Join { fork, .. }) if fork == id => {}
                    _ => issue(
                        format!("{loc}.join"),
                        "fork must reference its unique matching join".into(),
                    ),
                }
                for branch in branches {
                    if !nodes.contains_key(branch.as_str()) {
                        issue(
                            format!("{loc}.branches"),
                            format!("unknown branch {branch}"),
                        );
                    }
                    edges.entry(id.clone()).or_default().insert(branch.clone());
                }
            }
            Node::Join { id, fork, next } => {
                match nodes.get(fork.as_str()) {
                    Some(Node::Fork { join, .. }) if join == id => {}
                    _ => issue(
                        format!("{loc}.fork"),
                        "join must reference its owning fork".into(),
                    ),
                }
                if !nodes.contains_key(next.as_str()) {
                    issue(
                        format!("{loc}.next"),
                        format!("unknown continuation {next}"),
                    );
                }
                edges.entry(id.clone()).or_default().insert(next.clone());
            }
            _ => {}
        }
    }
    if graph.max_runtime_seconds == Some(0) {
        issue("max_runtime_seconds".into(), "must be positive".into());
    }
    if let Some(handler) = &graph.on_runtime_limit {
        if !nodes.contains_key(handler.as_str()) {
            issue(
                "on_runtime_limit".into(),
                format!("unknown handler {handler}"),
            );
        }
        if graph.max_runtime_seconds.is_none() {
            issue(
                "on_runtime_limit".into(),
                "handler requires a runtime budget".into(),
            );
        }
    }
    if !errors.is_empty() {
        return Err(Diagnostics(errors));
    }
    // All references are valid from here, so graph analysis can safely index nodes.
    let mut errors = Vec::new();
    let mut issue = |location: String, message: String| {
        errors.push(Diagnostic::new(
            source,
            format!("workflow.{}.{}", graph.id, location),
            message,
        ))
    };
    // These are implicit entries, not edges from an already active node. Neither
    // starts with an owning parallel round, even if a later loop reaches a fork.
    let mut external_entries = vec![("entry", graph.entry.as_str())];
    external_entries.extend(
        graph
            .on_runtime_limit
            .as_deref()
            .map(|handler| ("on_runtime_limit", handler)),
    );
    for (location, target) in &external_entries {
        if matches!(nodes[*target], Node::Join { .. }) {
            issue(
                (*location).into(),
                format!("cannot enter parallel join {target} without its owning fork"),
            );
        }
    }
    let mut starts = vec![graph.entry.clone()];
    starts.extend(graph.on_runtime_limit.iter().cloned());
    let reached = reachable(starts, &edges, None);
    for id in nodes.keys() {
        if !reached.contains(*id) {
            issue(format!("nodes.{id}"), "unreachable node".into());
        }
    }
    let terminals: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|n| matches!(n, Node::Terminal { .. }))
        .map(|n| n.id().to_owned())
        .collect();
    if terminals.is_empty() {
        issue("nodes".into(), "at least one terminal is required".into());
    }
    let mut reverse = Edges::new();
    for (from, next) in &edges {
        for target in next {
            reverse
                .entry(target.clone())
                .or_default()
                .insert(from.clone());
        }
    }
    // Runtime expiry is a global exceptional path, not a normal branch escape.
    if let Some(handler) = &graph.on_runtime_limit {
        reverse
            .entry(handler.clone())
            .or_default()
            .extend(nodes.keys().map(|s| (*s).to_owned()));
    }
    let can_finish = reachable(terminals, &reverse, None);
    for id in nodes.keys() {
        if !can_finish.contains(*id) {
            issue(
                format!("nodes.{id}"),
                "node has no path to completion".into(),
            );
        }
    }
    for node in &graph.nodes {
        let Node::Fork { id, branches, join } = node else {
            continue;
        };
        let mut regions: Vec<BTreeSet<String>> = Vec::new();
        let mut union = BTreeSet::new();
        for entry in branches {
            let mut region = reachable([entry.clone()], &edges, Some(join));
            if !region.remove(join) {
                issue(
                    format!("nodes.{id}.branches.{entry}"),
                    "branch cannot reach its join".into(),
                );
            }
            if region.contains(id) {
                issue(
                    format!("nodes.{id}.branches.{entry}"),
                    "branch re-enters its fork before joining".into(),
                );
            }
            if region
                .iter()
                .any(|n| matches!(nodes[n.as_str()], Node::Terminal { .. }))
            {
                issue(
                    format!("nodes.{id}.branches.{entry}"),
                    "branch exits to a terminal before joining".into(),
                );
            }
            if regions.iter().any(|r| !r.is_disjoint(&region)) {
                issue(
                    format!("nodes.{id}.branches.{entry}"),
                    "parallel branches overlap or cross".into(),
                );
            }
            for (from, next) in &edges {
                for target in next.intersection(&region) {
                    if !(region.contains(from) || from == id && target == entry) {
                        issue(
                            format!("nodes.{from}"),
                            format!("route enters branch {entry} outside its fork"),
                        );
                    }
                }
            }
            union.extend(region.iter().cloned());
            regions.push(region);
        }
        for (location, target) in &external_entries {
            if union.contains(*target) {
                issue(
                    (*location).into(),
                    format!(
                        "cannot enter parallel branch at {target} without its owning fork {id}"
                    ),
                );
            }
        }
        for (from, next) in &edges {
            if next.contains(join)
                && !union.contains(from)
                && !(from == id && branches.contains(join))
            {
                issue(
                    format!("nodes.{from}"),
                    format!("route enters join {join} outside its branches"),
                );
            }
        }
    }
    if errors.is_empty() {
        Ok(graph)
    } else {
        Err(Diagnostics(errors))
    }
}
