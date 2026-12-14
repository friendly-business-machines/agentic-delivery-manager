//! Version-2 issue intent/binding evidence. These records contain no live clients,
//! credentials, filesystem handles, or permission to release a provider call.
use super::records::*;
use crate::{
    issues::*,
    model::{Context, Node},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSendStage {
    Prepared,
    MayHaveStarted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueOperationRecord {
    pub prepared: PreparedIssueRequest,
    pub stage: IssueSendStage,
}
impl IssueOperationRecord {
    pub fn validate(&self, header: &FrozenRun, visit: &Visit) -> Result<()> {
        self.prepared.validate(header, visit)?;
        if self.stage == IssueSendStage::Prepared && visit.started {
            return Err("prepared-only issue record cannot have external start evidence".into());
        }
        Ok(())
    }
}

/// A local send permit is returned only after its durable boundary commits.
/// It cannot be cloned, deserialized, or manufactured outside this crate.
///
/// ```compile_fail
/// use agentic_delivery_manager::runner::issue_records::IssueReleasePermit;
/// fn duplicate(permit: IssueReleasePermit) { let _ = permit.clone(); }
/// ```
/// ```compile_fail
/// use agentic_delivery_manager::runner::issue_records::IssueReleasePermit;
/// let _: IssueReleasePermit = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct IssueReleasePermit {
    prepared: PreparedIssueRequest,
}
impl IssueReleasePermit {
    pub(crate) fn new(prepared: PreparedIssueRequest) -> Self {
        Self { prepared }
    }
    pub fn prepared(&self) -> &PreparedIssueRequest {
        &self.prepared
    }
    pub fn into_prepared(self) -> PreparedIssueRequest {
        self.prepared
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueLedger {
    pub operations: BTreeMap<OperationId, IssueOperationRecord>,
    pub bindings: BTreeMap<TokenId, IssueBindingRecord>,
    pub results: BTreeMap<OperationId, super::issue_results::IssueResultRecord>,
    pub reconciliation: BTreeMap<u64, super::issue_reconciliation::IssueReconciliationRecord>,
}

pub fn issue_digest(value: &impl Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueBindingRecord {
    pub token: TokenId,
    pub context: VisitContext,
    pub proposal_issues: BTreeMap<String, IssueRef>,
    pub task_issues: BTreeMap<String, IssueRef>,
}
impl IssueBindingRecord {
    pub fn validate(&self, header: &FrozenRun) -> Result<()> {
        if !matches!(header.format_version, 2 | 3) || self.context.proposal != header.proposal {
            return Err("issue binding has an invalid run version or proposal".into());
        }
        if self.context.task.is_none() && !self.task_issues.is_empty() {
            return Err("task issue bindings require an explicit task identity".into());
        }
        for (connection, reference) in self.proposal_issues.iter().chain(&self.task_issues) {
            validate_reference(header, connection, reference, true)?;
        }
        Ok(())
    }
    pub fn issue(&self, context: Context, connection: &str) -> Option<&IssueRef> {
        match context {
            Context::Proposal => self.proposal_issues.get(connection),
            Context::Task => self.task_issues.get(connection),
        }
    }
}
pub(crate) fn validate_reference(
    header: &FrozenRun,
    name: &str,
    reference: &IssueRef,
    primary: bool,
) -> Result<()> {
    reference.validate_connection(name)?;
    let connection = header
        .factory
        .issue_trackers
        .get(name)
        .ok_or("unknown issue connection in record")?;
    if reference.provider != connection.provider()
        || primary && reference.scope != connection.scope()?
    {
        return Err("issue record reference does not match frozen provider/scope".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedIssueRequest {
    pub schema_version: u32,
    pub run: RunId,
    pub visit: VisitId,
    pub operation: OperationId,
    pub request: IssueRequest,
    pub request_fingerprint: String,
    pub connection_fingerprint: String,
    pub binding_snapshot: Option<IssueBindingRecord>,
}
impl PreparedIssueRequest {
    pub fn new(
        header: &FrozenRun,
        visit: &Visit,
        request: IssueRequest,
        binding_snapshot: Option<IssueBindingRecord>,
    ) -> Result<Self> {
        let connection = header
            .factory
            .issue_trackers
            .get(&request.connection)
            .ok_or("unknown issue connection")?;
        let value = Self {
            schema_version: 1,
            run: header.run.clone(),
            visit: visit.id.clone(),
            operation: visit
                .operation
                .clone()
                .ok_or("issue visit needs operation identity")?,
            request_fingerprint: issue_digest(&request)?,
            connection_fingerprint: issue_digest(connection)?,
            request,
            binding_snapshot,
        };
        value.validate(header, visit)?;
        Ok(value)
    }
    pub fn validate(&self, header: &FrozenRun, visit: &Visit) -> Result<()> {
        if self.schema_version != 1
            || !matches!(header.format_version, 2 | 3)
            || self.run != header.run
            || self.visit != visit.id
            || visit.operation.as_ref() != Some(&self.operation)
            || visit.context.proposal != header.proposal
        {
            return Err(
                "prepared issue request version/operation/visit attribution mismatch".into(),
            );
        }
        self.request.validate()?;
        let Node::Issue {
            tracker,
            operation,
            target,
            arguments,
            request_file,
            context,
            ..
        } = header
            .graph()
            .node(&visit.node)
            .ok_or("missing issue node")?
        else {
            return Err("prepared issue request belongs to a non-issue node".into());
        };
        let tracker = header
            .issue_connection(tracker)
            .ok_or("starting issue reference is unavailable")?;
        if *context == Context::Task && visit.context.task.is_none() {
            return Err("task issue request lacks task identity".into());
        }
        if self.request.connection != tracker || self.request.action.operation() != *operation {
            return Err("prepared issue request changes the prescribed tracker/operation".into());
        }
        let connection = header
            .factory
            .issue_trackers
            .get(tracker)
            .ok_or("unknown issue connection")?;
        if self.request_fingerprint != issue_digest(&self.request)?
            || self.connection_fingerprint != issue_digest(connection)?
        {
            return Err("prepared issue request or frozen connection fingerprint mismatch".into());
        }
        if let Some(reference) = self.request.action.target() {
            validate_reference(header, tracker, reference, true)?;
        }
        match &self.request.action {
            IssueAction::RelationAdd { other, .. } => {
                validate_reference(header, tracker, other, false)?
            }
            IssueAction::List { query } => {
                if let Some(parent) = &query.parent {
                    validate_reference(header, tracker, parent, false)?;
                }
            }
            _ => {}
        }
        match target {
            Some(IssueTarget::Starting(_))
                if self.request.action.target() != header.starting_issue() =>
            {
                return Err("prepared issue request changes its starting issue target".into());
            }
            Some(IssueTarget::Literal(reference))
                if self.request.action.target() != Some(reference) =>
            {
                return Err("prepared issue request changed its literal target".into());
            }
            Some(IssueTarget::Context(selector)) => {
                let binding = self
                    .binding_snapshot
                    .as_ref()
                    .ok_or("context issue target needs captured binding")?;
                binding.validate(header)?;
                if binding.token != visit.token
                    || binding.context != visit.context
                    || binding.issue(selector.context, tracker).is_none()
                    || binding.issue(selector.context, tracker) != self.request.action.target()
                {
                    return Err("captured issue binding does not match visit/context/target".into());
                }
            }
            _ => {}
        }
        if !matches!(target, Some(IssueTarget::Context(_))) && self.binding_snapshot.is_some() {
            return Err("unexpected issue context binding snapshot".into());
        }
        if request_file.is_none() {
            let expected =
                IssueArguments::decode(*operation, arguments.clone().unwrap_or_default())?
                    .bind(self.request.action.target().cloned())?;
            if expected != self.request.action {
                return Err("prepared issue request changes frozen inline arguments".into());
            }
        }
        Ok(())
    }
}
