//! Explicit, nonblocking identity-to-issue lookup. No tracker query, task
//! selection, ownership, or result-to-context inference is supplied here.
use super::records::*;
use crate::{issues::IssueRef, model::Context};

#[derive(Debug, Clone)]
pub struct IssueBindingActivation {
    pub run: RunId,
    pub token: TokenId,
    pub node: String,
    pub context: VisitContext,
    pub lineage: Vec<Branch>,
    pub connection: String,
    pub target_context: Context,
}
/// Return only a supplied qualified binding, or None to wait. The lookup must be
/// promptly returning and nonblocking, like the existing task-context port.
/// Receiving query results never calls a binding setter or this lookup.
pub trait IssueBindingPort: Send + Sync {
    fn lookup(&self, activation: &IssueBindingActivation) -> Result<Option<IssueRef>>;
}
pub struct NoIssueBindings;
impl IssueBindingPort for NoIssueBindings {
    fn lookup(&self, _: &IssueBindingActivation) -> Result<Option<IssueRef>> {
        Ok(None)
    }
}
