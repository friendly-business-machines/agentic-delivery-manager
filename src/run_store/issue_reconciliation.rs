use super::*;
use crate::issues::SanitizedIssueReason;
impl RunStore {
    /// Persist uncertainty; never interpret a missing adapter handle as nonexecution.
    pub async fn mark_issue_uncertain(
        &mut self,
        attribution: IssueAttribution,
        expected_revision: u64,
        reason: SanitizedIssueReason,
    ) -> Result<RunState> {
        attribution.validate(&self.view)?;
        if expected_revision != self.view.state.revision
            || self
                .view
                .issues
                .results
                .contains_key(&attribution.operation)
            || self.view.issues.operations[&attribution.operation].stage
                != IssueSendStage::MayHaveStarted
        {
            return Err("stale or inapplicable uncertainty guard".into());
        }
        let mut state = self.view.state.clone();
        state
            .uncertain
            .insert(attribution.operation, reason.into_string());
        state.phase = Phase::ReconciliationRequired;
        state.runtime.clock_paused = false;
        state.clean_checkpoint = false;
        self.commit(state, Archive::default(), "issue_uncertain")
            .await
    }
    /// Trust is explicitly placed in the embedding's attributable completion/quiescence
    /// attestation. ADM checks identities, schema, revisions and preserved evidence;
    /// it does not independently verify that attestation against remote current state.
    pub async fn reconcile_issue_result(
        &mut self,
        evidence: IssueReconciliation,
    ) -> Result<RunState> {
        let prepared = evidence.attribution.validate(&self.view)?.clone();
        if evidence.expected_revision != self.view.state.revision
            || !evidence.quiescent
            || self.view.issues.results.contains_key(&prepared.operation)
            || self.view.issues.operations[&prepared.operation].stage
                != IssueSendStage::MayHaveStarted
        {
            return Err("stale, nonquiescent, or already resolved issue attestation".into());
        }
        let visit = self
            .view
            .state
            .visits
            .get(&prepared.visit)
            .ok_or("reconciliation needs its original active visit")?;
        let result = IssueResultRecord::new(
            &self.view.header,
            visit,
            Some(&prepared),
            evidence.result,
            IssueResultOrigin::Provider {
                external_started: evidence.external_started,
            },
        )?;
        let record = IssueReconciliationRecord {
            schema_version: 1,
            run: self.view.header.run.clone(),
            visit: prepared.visit.clone(),
            operation: prepared.operation.clone(),
            epoch: self.view.state.epoch,
            expected_revision: evidence.expected_revision,
            revision: evidence
                .expected_revision
                .checked_add(1)
                .ok_or("revision exhausted")?,
            request_fingerprint: prepared.request_fingerprint.clone(),
            result_fingerprint: result.fingerprint()?,
            provenance: evidence.provenance.into_string(),
            quiescent: true,
        };
        let mut state = self.view.state.clone();
        state.uncertain.remove(&prepared.operation);
        self.commit(
            state,
            Archive {
                issue_results: vec![result],
                issue_reconciliation: vec![record],
                ..Archive::default()
            },
            "issue_reconciled",
        )
        .await
    }
    /// Offline, read-only operation inspection. No credential or tracker port is involved.
    pub async fn inspect_issue(
        root: &Path,
        run: &RunId,
        operation: &OperationId,
    ) -> Result<IssueInspection> {
        let directory = checked_directory(root, run)?;
        let run = run.clone();
        let operation = operation.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = connection(&directory.join("run.sqlite3"), false)?;
            let tx = db.transaction().map_err(error)?;
            let view = load(&tx, &run)?;
            let prepared = view.issues.operations.get(&operation);
            let result = view.issues.results.get(&operation);
            let visit = prepared
                .map(|r| r.prepared.visit.clone())
                .or_else(|| result.map(|r| r.receipt.visit.clone()))
                .ok_or("unknown issue operation")?;
            let visit: Visit =
                existing(&tx, "visits", visit.as_str())?.ok_or("missing issue visit history")?;
            let inspection = IssueInspection {
                run,
                operation: operation.clone(),
                revision: view.state.revision,
                epoch: view.state.epoch,
                visit,
                prepared: prepared.map(|r| r.prepared.clone()),
                send_stage: prepared.map(|r| r.stage),
                result: result.cloned(),
                uncertainty: view.state.uncertain.get(&operation).cloned().or_else(|| {
                    if prepared.is_some_and(|r| r.stage == IssueSendStage::MayHaveStarted)
                        && result.is_none()
                    {
                        Some("send released; no attributable result is recorded".into())
                    } else {
                        None
                    }
                }),
                reconciliation: view
                    .issues
                    .reconciliation
                    .values()
                    .filter(|r| r.operation == operation)
                    .cloned()
                    .collect(),
            };
            tx.commit().map_err(error)?;
            Ok(inspection)
        })
        .await
        .map_err(error)?
    }
}
