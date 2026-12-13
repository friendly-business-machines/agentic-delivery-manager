use super::*;
use crate::issues::SanitizedIssueResult;
impl RunStore {
    /// Persist a confirmed, sanitized result without publishing files or taking a route.
    pub async fn record_issue_result(
        &mut self,
        attribution: IssueAttribution,
        safe: SanitizedIssueResult,
        origin: IssueResultOrigin,
    ) -> Result<RunState> {
        let prepared = attribution.validate(&self.view)?.clone();
        if let Some(old) = self.view.issues.results.get(&attribution.operation) {
            if old.receipt.result != *safe.result()
                || old.receipt.origin != origin
                || old.receipt.redacted != safe.redacted()
            {
                return Err("conflicting result for completed issue operation".into());
            }
            return Ok(self.view.state.clone());
        }
        let visit = self
            .view
            .state
            .visits
            .get(&attribution.visit)
            .ok_or("issue result has no active visit")?;
        let result =
            IssueResultRecord::new(&self.view.header, visit, Some(&prepared), safe, origin)?;
        let mut state = self.view.state.clone();
        state.uncertain.remove(&attribution.operation);
        self.commit(
            state,
            Archive {
                issue_results: vec![result],
                ..Archive::default()
            },
            "issue_result_recorded",
        )
        .await
    }
    /// A pre-dispatch failure retains its declaration identity, never raw invalid input.
    pub async fn record_issue_rejection(
        &mut self,
        state: RunState,
        visit: &VisitId,
        safe: SanitizedIssueResult,
    ) -> Result<RunState> {
        let visit = state
            .visits
            .get(visit)
            .ok_or("local issue rejection lacks its visit")?;
        let operation = visit
            .operation
            .as_ref()
            .ok_or("local issue rejection lacks operation")?;
        if self.view.issues.operations.contains_key(operation)
            || self.view.issues.results.contains_key(operation)
        {
            return Err(
                "local issue rejection cannot replace a prepared or resolved operation".into(),
            );
        }
        let result = IssueResultRecord::new(
            &self.view.header,
            visit,
            None,
            safe,
            IssueResultOrigin::Local,
        )?;
        self.commit(
            state,
            Archive {
                issue_results: vec![result],
                ..Archive::default()
            },
            "issue_local_rejection",
        )
        .await
    }
    /// Called only after the workspace publisher confirms these exact receipt bytes.
    /// This acknowledges local file evidence, not a new provider operation.
    pub async fn acknowledge_issue_artifact(
        &mut self,
        operation: &OperationId,
        digest: &str,
    ) -> Result<RunState> {
        let mut result = self
            .view
            .issues
            .results
            .get(operation)
            .ok_or("issue result is not durable")?
            .clone();
        if result.fingerprint()? != digest {
            return Err("issue artifact acknowledgement has wrong content digest".into());
        }
        let artifact = result
            .artifact
            .as_mut()
            .ok_or("issue node has no declared result artifact")?;
        if let IssuePublication::Published { digest: old } = &artifact.publication {
            return if old == digest {
                Ok(self.view.state.clone())
            } else {
                Err("conflicting issue artifact acknowledgement".into())
            };
        }
        artifact.publication = IssuePublication::Published {
            digest: digest.into(),
        };
        self.commit(
            self.view.state.clone(),
            Archive {
                issue_results: vec![result],
                ..Archive::default()
            },
            "issue_artifact_published",
        )
        .await
    }
}
