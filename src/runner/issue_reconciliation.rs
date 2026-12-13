//! Explicit embedding attestations, not inferred provider-side exactly-once proofs.
use super::{issue_records::*, issue_results::*, records::*};
use crate::issues::{SanitizedIssueReason, SanitizedIssueResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct IssueReconciliation {
    pub attribution: IssueAttribution,
    pub expected_revision: u64,
    pub provenance: SanitizedIssueReason,
    /// Attests completion of the attributable operation and quiescence of its execution scope.
    pub quiescent: bool,
    pub external_started: bool,
    pub result: SanitizedIssueResult,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueReconciliationRecord {
    pub schema_version: u32,
    pub run: RunId,
    pub visit: VisitId,
    pub operation: OperationId,
    pub epoch: u64,
    pub expected_revision: u64,
    pub revision: u64,
    pub request_fingerprint: String,
    pub result_fingerprint: String,
    pub provenance: String,
    pub quiescent: bool,
}
impl IssueReconciliationRecord {
    pub fn validate(
        &self,
        header: &FrozenRun,
        state: &RunState,
        ledger: &IssueLedger,
    ) -> Result<()> {
        let prepared = &ledger
            .operations
            .get(&self.operation)
            .ok_or("reconciliation lacks prepared operation")?
            .prepared;
        let result = ledger
            .results
            .get(&self.operation)
            .ok_or("reconciliation lacks recorded result")?;
        if self.schema_version != 1
            || self.run != header.run
            || self.visit != prepared.visit
            || self.epoch == 0
            || self.epoch > state.epoch
            || self.expected_revision.checked_add(1) != Some(self.revision)
            || self.revision > state.revision
            || self.request_fingerprint != prepared.request_fingerprint
            || self.result_fingerprint != result.fingerprint()?
            || self.provenance.trim().is_empty()
            || self.provenance.len() > 64 * 1024
            || self.provenance.contains('\0')
            || !self.quiescent
        {
            return Err("invalid issue reconciliation provenance/attribution".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueInspection {
    pub run: RunId,
    pub operation: OperationId,
    pub revision: u64,
    pub epoch: u64,
    pub visit: Visit,
    pub prepared: Option<PreparedIssueRequest>,
    pub send_stage: Option<IssueSendStage>,
    pub result: Option<IssueResultRecord>,
    pub uncertainty: Option<String>,
    pub reconciliation: Vec<IssueReconciliationRecord>,
}
