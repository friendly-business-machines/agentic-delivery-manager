use crate::{
    diagnostic::{Diagnostic, Diagnostics, Result},
    evaluation::{DECLARATION_API, evaluate},
    model::{Limits, ResolvedFactory, SourcedWorkflow},
    sources::capture_factory,
    validation::validate_workflow_in_factory,
};
use std::{collections::BTreeMap, path::Path};

pub fn load_factory(project: &Path) -> Result<ResolvedFactory> {
    load_factory_with_limits(project, &Limits::default())
}

pub fn load_factory_with_limits(project: &Path, limits: &Limits) -> Result<ResolvedFactory> {
    let captured = capture_factory(project, limits)?;
    let mut workflows = BTreeMap::<String, SourcedWorkflow>::new();
    let mut errors = Vec::new();
    for (source, code) in &captured.workflow_sources {
        match evaluate(source, code, &captured.modules, limits).and_then(|graph| {
            validate_workflow_in_factory(
                graph,
                source,
                &captured.agents,
                captured.schema_version,
                &captured.issue_trackers,
                limits,
            )
        }) {
            Ok(graph) => {
                if let Some(previous) = workflows.get(&graph.id) {
                    errors.push(Diagnostic::new(
                        source,
                        "workflow.id",
                        format!(
                            "duplicate workflow {}; first defined in {}",
                            graph.id, previous.source
                        ),
                    ));
                } else {
                    workflows.insert(
                        graph.id.clone(),
                        SourcedWorkflow {
                            source: source.clone(),
                            graph,
                        },
                    );
                }
            }
            Err(problem) => errors.extend(problem.0),
        }
    }
    if !errors.is_empty() {
        return Err(Diagnostics(errors));
    }
    Ok(ResolvedFactory {
        schema_version: captured.schema_version,
        name: captured.name,
        agents: captured.agents,
        skills: captured.skills,
        workflows,
        sources: captured.sources,
        declaration_api: DECLARATION_API.into(),
        interpreter_version: "monty-1.5.0".into(),
        issue_trackers: captured.issue_trackers,
    })
}
