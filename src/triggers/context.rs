//! Typed starting input, separate from task/proposal business roles.
use super::StartingTrigger;
use crate::{issues::IssueRef, model::ResolvedFactory};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StartingOrigin {
    Manual {
        invocation: String,
        issue: Option<IssueRef>,
    },
    Issue {
        issue: IssueRef,
    },
}
impl StartingOrigin {
    pub fn issue(&self) -> Option<&IssueRef> {
        match self {
            Self::Manual { issue, .. } => issue.as_ref(),
            Self::Issue { issue } => Some(issue),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartingContext {
    pub activation: String,
    pub trigger: String,
    pub origin: StartingOrigin,
}
impl StartingContext {
    pub fn validate(&self, factory: &ResolvedFactory, workflow: &str) -> Result<(), String> {
        if factory.schema_version != 3 || self.activation.is_empty() || self.activation.len() > 256
        {
            return Err("invalid starting context identity/version".into());
        }
        let graph = &factory
            .workflows
            .get(workflow)
            .ok_or("unknown starting workflow")?
            .graph;
        let trigger = graph
            .triggers
            .iter()
            .find(|t| t.id() == self.trigger)
            .ok_or("starting trigger is not declared")?;
        match (&self.origin, trigger) {
            (StartingOrigin::Manual { invocation, .. }, StartingTrigger::Manual { .. })
                if !invocation.is_empty() && invocation.len() <= 256 => {}
            (StartingOrigin::Issue { issue }, StartingTrigger::Issue { tracker, .. })
                if issue.connection == *tracker => {}
            _ => return Err("starting context does not match declared trigger type/source".into()),
        }
        if let Some(issue) = self.origin.issue() {
            issue.validate()?;
            let connection = factory
                .issue_trackers
                .get(&issue.connection)
                .ok_or("starting issue connection is not configured")?;
            if issue.provider != connection.provider() || issue.scope != connection.scope()? {
                return Err("starting issue belongs to another provider/scope".into());
            }
        }
        Ok(())
    }
}
