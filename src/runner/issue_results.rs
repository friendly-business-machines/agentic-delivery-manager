//! Durable, attributable results and repository projection receipts.
use super::{issue_records::*, records::*};
use crate::{issues::*, model::Node};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueAttribution {
    pub run: RunId,
    pub visit: VisitId,
    pub operation: OperationId,
    pub epoch: u64,
    pub request_fingerprint: String,
}
impl IssueAttribution {
    pub fn new(prepared: &PreparedIssueRequest, epoch: u64) -> Self {
        Self {
            run: prepared.run.clone(),
            visit: prepared.visit.clone(),
            operation: prepared.operation.clone(),
            request_fingerprint: prepared.request_fingerprint.clone(),
            epoch,
        }
    }
    pub fn validate<'a>(
        &self,
        view: &'a crate::run_store::RunView,
    ) -> Result<&'a PreparedIssueRequest> {
        let record = view
            .issues
            .operations
            .get(&self.operation)
            .ok_or("unknown issue operation")?;
        if self.run != view.header.run
            || self.epoch != view.state.epoch
            || self.visit != record.prepared.visit
            || self.request_fingerprint != record.prepared.request_fingerprint
        {
            return Err("stale or foreign issue result attribution".into());
        }
        Ok(&record.prepared)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueResultOrigin {
    Local,
    Provider { external_started: bool },
}
impl IssueResultOrigin {
    pub fn external_started(self) -> bool {
        matches!(
            self,
            Self::Provider {
                external_started: true
            }
        )
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueResultReceipt {
    pub schema_version: u32,
    pub run: RunId,
    pub visit: VisitId,
    pub operation: OperationId,
    pub declaration_fingerprint: String,
    pub request_fingerprint: Option<String>,
    pub origin: IssueResultOrigin,
    pub redacted: bool,
    pub result: IssueResult,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssuePublication {
    Pending,
    Published { digest: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueArtifactProjection {
    pub path: String,
    pub publication: IssuePublication,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueResultRecord {
    pub receipt: IssueResultReceipt,
    pub artifact: Option<IssueArtifactProjection>,
}
fn component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
pub fn issue_artifact_path(header: &FrozenRun, visit: &Visit) -> Result<Option<String>> {
    let Node::Issue { result_file, .. } = header
        .graph()
        .node(&visit.node)
        .ok_or("missing issue node")?
    else {
        return Err("result projection requires an issue node".into());
    };
    result_file
        .as_ref()
        .map(|pattern| issue_workspace_path(pattern, header, visit, true))
        .transpose()
}
pub fn issue_workspace_path(
    pattern: &str,
    header: &FrozenRun,
    visit: &Visit,
    result: bool,
) -> Result<String> {
    validate_issue_path(pattern, result)?;
    let path = pattern
        .replace("{run}", &component(header.run.as_str()))
        .replace("{token}", &component(visit.token.as_str()))
        .replace("{visit}", &component(visit.id.as_str()));
    validate_issue_path(&path, false)?;
    Ok(path)
}
fn same_issue(left: &IssueRef, right: &IssueRef) -> bool {
    left.connection == right.connection
        && left.provider == right.provider
        && left.scope == right.scope
        && match (&left.native, &right.native) {
            (
                NativeIssueId::Number {
                    number: a,
                    api_id: x,
                },
                NativeIssueId::Number {
                    number: b,
                    api_id: y,
                },
            ) => a == b && !(x.is_some() && y.is_some() && x != y),
            (NativeIssueId::Local { id: a }, NativeIssueId::Local { id: b }) => a == b,
            (NativeIssueId::Linear { id: a, .. }, NativeIssueId::Linear { id: b, .. }) => a == b,
            _ => false,
        }
}
fn local_result(result: &IssueResult) -> bool {
    if result.operation == Operation::Capabilities && result.outcome == Outcome::Succeeded {
        return true;
    }
    result.error.as_ref().is_some_and(|error| {
        matches!(
            error.kind,
            ErrorKind::InvalidInput
                | ErrorKind::Authentication
                | ErrorKind::Permission
                | ErrorKind::Unsupported
                | ErrorKind::Limit
                | ErrorKind::UnsupportedVersion
        )
    })
}
impl IssueResultRecord {
    pub fn new(
        header: &FrozenRun,
        visit: &Visit,
        prepared: Option<&PreparedIssueRequest>,
        safe: SanitizedIssueResult,
        origin: IssueResultOrigin,
    ) -> Result<Self> {
        let result = Self {
            receipt: IssueResultReceipt {
                schema_version: 1,
                run: header.run.clone(),
                visit: visit.id.clone(),
                operation: visit
                    .operation
                    .clone()
                    .ok_or("issue visit needs an operation")?,
                declaration_fingerprint: issue_digest(
                    header
                        .graph()
                        .node(&visit.node)
                        .ok_or("missing issue node")?,
                )?,
                request_fingerprint: prepared.map(|p| p.request_fingerprint.clone()),
                origin,
                redacted: safe.redacted(),
                result: safe.into_result(),
            },
            artifact: issue_artifact_path(header, visit)?.map(|path| IssueArtifactProjection {
                path,
                publication: IssuePublication::Pending,
            }),
        };
        result.validate(header, visit, prepared)?;
        Ok(result)
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(&self.receipt).map_err(|e| e.to_string())
    }
    pub fn fingerprint(&self) -> Result<String> {
        issue_digest(&self.receipt)
    }
    pub fn completion(&self) -> Result<Completion> {
        if self
            .artifact
            .as_ref()
            .is_some_and(|a| !matches!(a.publication, IssuePublication::Published { .. }))
        {
            return Err("issue artifact publication is still pending".into());
        }
        Ok(Completion::Issue {
            outcome: self.receipt.result.outcome,
            result_fingerprint: self.fingerprint()?,
            external_started: self.receipt.origin.external_started(),
        })
    }
    pub fn validate(
        &self,
        header: &FrozenRun,
        visit: &Visit,
        prepared: Option<&PreparedIssueRequest>,
    ) -> Result<()> {
        let receipt = &self.receipt;
        let node = header
            .graph()
            .node(&visit.node)
            .ok_or("missing result node")?;
        let Node::Issue {
            tracker, operation, ..
        } = node
        else {
            return Err("issue result belongs to another node kind".into());
        };
        if !matches!(header.format_version, 2 | 3)
            || receipt.schema_version != 1
            || receipt.run != header.run
            || receipt.visit != visit.id
            || visit.operation.as_ref() != Some(&receipt.operation)
            || receipt.result.operation != *operation
            || receipt.declaration_fingerprint != issue_digest(node)?
        {
            return Err("issue result identity/declaration mismatch".into());
        }
        receipt.result.validate()?;
        if receipt.result.operation.is_mutation()
            && receipt.result.outcome == Outcome::Succeeded
            && matches!(
                receipt.origin,
                IssueResultOrigin::Provider {
                    external_started: false
                }
            )
        {
            return Err("successful mutation requires attributable external start evidence".into());
        }
        if self.bytes()?.len() > 8 * 1024 * 1024 {
            return Err("issue result exceeds durable size bound".into());
        }
        if receipt
            .result
            .error
            .as_ref()
            .is_some_and(|e| e.message.len() + e.code.as_ref().map_or(0, String::len) > 64 * 1024)
        {
            return Err("issue diagnostic exceeds durable size bound".into());
        }
        if receipt.request_fingerprint != prepared.map(|p| p.request_fingerprint.clone()) {
            return Err("issue result request fingerprint mismatch".into());
        }
        if receipt.origin == IssueResultOrigin::Local {
            if !local_result(&receipt.result) {
                return Err(
                    "local issue result does not establish a definitive local rejection".into(),
                );
            }
        } else if prepared.is_none() {
            return Err("provider result has no prepared request".into());
        }
        let tracker = header.issue_connection(tracker).unwrap_or(tracker);
        let target = prepared.and_then(|p| p.request.action.target());
        let primary = |reference: &IssueRef| -> Result<()> {
            super::issue_records::validate_reference(header, tracker, reference, true)?;
            if let Some(target) = target
                && !same_issue(target, reference)
            {
                return Err("issue result references a different target".into());
            }
            Ok(())
        };
        let relation = |value: &Relationship| -> Result<()> {
            primary(&value.issue)?;
            super::issue_records::validate_reference(header, tracker, &value.other, false)
        };
        match &receipt.result.data {
            ResultData::Issue(value) => primary(&value.reference)?,
            ResultData::Issues(page) => {
                for value in &page.items {
                    primary(&value.reference)?;
                }
            }
            ResultData::Comment(value) => primary(&value.issue)?,
            ResultData::Comments(page) => {
                for value in &page.items {
                    primary(&value.issue)?;
                }
            }
            ResultData::Relationship(value) => relation(value)?,
            ResultData::Relationships(page) => {
                for value in &page.items {
                    relation(value)?;
                }
            }
            ResultData::Acknowledgement {
                reference: Some(value),
            } => primary(value)?,
            _ => {}
        }
        let expected = issue_artifact_path(header, visit)?;
        if self.artifact.as_ref().map(|a| &a.path) != expected.as_ref() {
            return Err("issue artifact path differs from frozen declaration".into());
        }
        if let Some(IssueArtifactProjection {
            publication: IssuePublication::Published { digest },
            ..
        }) = &self.artifact
            && *digest != self.fingerprint()?
        {
            return Err("published issue artifact digest mismatch".into());
        }
        Ok(())
    }
}
