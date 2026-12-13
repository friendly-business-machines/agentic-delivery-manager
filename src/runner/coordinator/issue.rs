use super::*;
use crate::runner::{
    issue_execution::IssueDispatch, issue_preparation::*, issue_records::*, issue_results::*,
};
impl Actor {
    fn issue_commit(&mut self, result: Result<RunState>) -> Result<()> {
        match result {
            Ok(state) => {
                self.state = state;
                self.publish();
                Ok(())
            }
            Err(error) => {
                self.freeze(format!(
                    "durable issue progress cannot be confirmed: {error}"
                ));
                Err(self.problem.clone().expect("recorded problem"))
            }
        }
    }
    pub(super) async fn start_issue_preparation(
        &mut self,
        id: &TokenId,
        task: Option<TaskId>,
    ) -> Result<()> {
        let mut state = self.state.clone();
        let mut token = state.tokens.get(id).ok_or("missing issue token")?.clone();
        if let Some(task) = task {
            token.context.task = Some(task)
        }
        let binding = if let Some(Node::Issue {
            tracker,
            target: Some(crate::issues::IssueTarget::Context(selector)),
            ..
        }) = self.header.graph().node(&token.node)
        {
            let activation = crate::runner::issue_bindings::IssueBindingActivation {
                run: self.header.run.clone(),
                token: token.id.clone(),
                node: token.node.clone(),
                context: token.context.clone(),
                lineage: token.lineage.clone(),
                connection: tracker.clone(),
                target_context: selector.context,
            };
            let reference = self
                .executor
                .issue_binding(&activation)
                .map_err(|_| "explicit issue binding lookup failed")?;
            let Some(reference) = reference else {
                self.issue_waiting.insert(id.clone());
                token.position = TokenPosition::NeedsContext;
                state.tokens.insert(id.clone(), token);
                if state != self.state {
                    self.save(state, Archive::default(), "issue_binding_wait")
                        .await?;
                }
                return Ok(());
            };
            let mut binding = IssueBindingRecord {
                token: id.clone(),
                context: token.context.clone(),
                proposal_issues: BTreeMap::new(),
                task_issues: BTreeMap::new(),
            };
            match selector.context {
                Context::Proposal => binding.proposal_issues.insert(tracker.clone(), reference),
                Context::Task => binding.task_issues.insert(tracker.clone(), reference),
            };
            Some(binding)
        } else {
            None
        };
        state.tokens.insert(id.clone(), token.clone());
        state.scheduling_cursor = Some(id.clone());
        let mut visit = reducer::fresh_visit(&mut state, &token)?;
        let (operation, _) = state.allocate("operation")?;
        visit.operation = Some(OperationId::new(operation)?);
        visit.status = VisitStatus::Intent;
        // Reserve identities without making an unresolved request dispatchable.
        // A canceled preparation leaves gaps, not a fabricated prepared intent.
        state.clean_checkpoint = false;
        self.save(state, Archive::default(), "issue_identity_reserved")
            .await?;
        self.spawn_preparation(visit, None, binding)
    }
    fn spawn_preparation(
        &mut self,
        visit: Visit,
        prepared: Option<PreparedIssueRequest>,
        binding: Option<IssueBindingRecord>,
    ) -> Result<()> {
        let key = self.key(&visit)?;
        if self.has_task(&key) {
            return Ok(());
        }
        let input = IssuePreparationInput {
            header: Arc::new(self.header.clone()),
            visit: visit.clone(),
            prepared,
            binding,
        };
        let executor = self.executor.clone();
        let epoch = self.state.epoch;
        let effect_key = key.clone();
        let token = visit.token.clone();
        let abort = self.tasks.spawn(async move {
            let preparation = executor.prepare_issue(input).await;
            Effect {
                key: effect_key,
                visit: visit.id.clone(),
                epoch,
                purpose: Purpose::Prepare,
                result: Ok(Evidence::NeverStarted),
                preparation: Some(Box::new((visit, preparation))),
                publication: None,
            }
        });
        self.slots.insert(
            abort.id(),
            Slot {
                key,
                purpose: Purpose::Prepare,
                abort,
                token: Some(token),
            },
        );
        Ok(())
    }
    pub(super) async fn accept_issue_preparation(&mut self, effect: Effect) -> Result<()> {
        if effect.epoch != self.state.epoch {
            return Ok(());
        }
        let (visit, outcome) = *effect
            .preparation
            .ok_or("missing issue preparation result")?;
        if !reducer::can_advance(&self.state) {
            return Ok(());
        }
        let Some(token) = self.state.tokens.get(&visit.token) else {
            return Ok(());
        };
        if token.node != visit.node
            || token.context != visit.context
            || token.lineage != visit.lineage
        {
            return Err("issue preparation token changed".into());
        }
        let existing = self
            .store
            .view()
            .issues
            .operations
            .get(&effect.key.operation)
            .map(|r| r.prepared.clone());
        if let Some(old) = &existing {
            if old.visit != visit.id
                || !matches!(token.position,TokenPosition::Visiting {ref visit} if visit==&old.visit)
            {
                return Err("restored issue preparation has a foreign visit".into());
            }
        } else if !matches!(
            token.position,
            TokenPosition::Ready | TokenPosition::NeedsContext
        ) {
            return Ok(());
        }
        let outcome = outcome.map_err(
            |_| "issue preparation failed; check the explicitly configured preparation port",
        )?;
        if matches!(outcome, IssuePreparation::Waiting) {
            self.issue_waiting.insert(visit.token.clone());
            let mut state = self.state.clone();
            state
                .tokens
                .get_mut(&visit.token)
                .ok_or("missing waiting token")?
                .position = TokenPosition::NeedsContext;
            self.save(state, Archive::default(), "issue_binding_wait")
                .await?;
            return Ok(());
        }
        let mut state = self.state.clone();
        state
            .tokens
            .get_mut(&visit.token)
            .ok_or("missing prepared token")?
            .position = TokenPosition::Visiting {
            visit: visit.id.clone(),
        };
        state.visits.insert(visit.id.clone(), visit.clone());
        match outcome {
            IssuePreparation::Ready {
                prepared,
                authorization,
            } => {
                if existing
                    .as_ref()
                    .is_some_and(|old| old != prepared.as_ref())
                {
                    return Err("recovery changed the original issue request".into());
                }
                if existing.is_none() {
                    let result = self.store.prepare_issue(state, *prepared).await;
                    self.issue_commit(result)?;
                }
                self.account().await?;
                if !reducer::can_advance(&self.state) {
                    return Ok(());
                }
                let result = self.store.release_issue(&effect.key.operation).await;
                let permit = match result {
                    Ok(permit) => {
                        self.state = self.store.view().state.clone();
                        self.publish();
                        permit
                    }
                    Err(error) => {
                        self.freeze(format!(
                            "issue send release could not be confirmed: {error}"
                        ));
                        return Err(error);
                    }
                };
                let dispatch = IssueDispatch::new(permit, authorization)?;
                let request = DispatchRequest {
                    key: effect.key.clone(),
                    visit: visit.id.clone(),
                    epoch: self.state.epoch,
                    node: visit.node.clone(),
                    context: visit.context.clone(),
                    lineage: visit.lineage.clone(),
                    kind: RequestKind::Issue {
                        dispatch: Box::new(dispatch),
                    },
                };
                let executor = self.executor.clone();
                let events = self.events.clone();
                let key = effect.key.clone();
                let epoch = self.state.epoch;
                let visit_id = visit.id.clone();
                let abort = self.tasks.spawn(async move {
                    Effect {
                        key: key.clone(),
                        visit: visit_id,
                        epoch,
                        purpose: Purpose::Start,
                        result: executor.start(request, events).await,
                        preparation: None,
                        publication: None,
                    }
                });
                self.slots.insert(
                    abort.id(),
                    Slot {
                        key: effect.key,
                        purpose: Purpose::Start,
                        abort,
                        token: None,
                    },
                );
            }
            IssuePreparation::Rejected(safe) => {
                let result = if let Some(prepared) = existing {
                    self.store
                        .record_issue_result(
                            IssueAttribution::new(&prepared, self.state.epoch),
                            *safe,
                            IssueResultOrigin::Local,
                        )
                        .await
                } else {
                    self.store
                        .record_issue_rejection(state, &visit.id, *safe)
                        .await
                };
                self.issue_commit(result)?;
                self.finish_issue(&visit).await?;
            }
            IssuePreparation::Waiting => unreachable!(),
        }
        Ok(())
    }
    pub(super) async fn accept_issue_result(
        &mut self,
        visit: &Visit,
        result: crate::issues::SanitizedIssueResult,
        external_started: bool,
    ) -> Result<()> {
        let key = self.key(visit)?;
        let prepared = self
            .store
            .view()
            .issues
            .operations
            .get(&key.operation)
            .ok_or("typed issue result has no prepared request")?
            .prepared
            .clone();
        let result = self
            .store
            .record_issue_result(
                IssueAttribution::new(&prepared, self.state.epoch),
                result,
                IssueResultOrigin::Provider { external_started },
            )
            .await;
        self.issue_commit(result)?;
        self.executor.issue_result_recorded(&key);
        self.finish_issue(visit).await
    }
    async fn finish_issue(&mut self, visit: &Visit) -> Result<()> {
        let key = self.key(visit)?;
        let result = self
            .store
            .view()
            .issues
            .results
            .get(&key.operation)
            .ok_or("missing durable issue result")?
            .clone();
        if result.artifact.is_some() {
            return self.spawn_issue_publication(visit, result);
        }
        let completion = result.completion()?;
        self.observation(Observation {
            key,
            visit: visit.id.clone(),
            epoch: self.state.epoch,
            completion,
        })
        .await?;
        Ok(())
    }
    fn spawn_issue_publication(&mut self, visit: &Visit, result: IssueResultRecord) -> Result<()> {
        let key = self.key(visit)?;
        if self.has_task(&key) {
            return Ok(());
        }
        let executor = self.executor.clone();
        let effect_key = key.clone();
        let visit = visit.id.clone();
        let epoch = self.state.epoch;
        let abort = self.tasks.spawn(async move {
            let artifact = tokio::task::spawn_blocking(move || {
                crate::runner::issue_files::IssueArtifact::from_record(&result)
            })
            .await;
            let publication = match artifact {
                Ok(Ok(artifact)) => executor.publish_issue(artifact).await,
                _ => Err(crate::runner::issue_files::IssueFileError::Publication),
            };
            Effect {
                key: effect_key,
                visit,
                epoch,
                purpose: Purpose::Publish,
                result: Ok(Evidence::NeverStarted),
                preparation: None,
                publication: Some(publication),
            }
        });
        self.slots.insert(
            abort.id(),
            Slot {
                key,
                purpose: Purpose::Publish,
                abort,
                token: None,
            },
        );
        Ok(())
    }
    pub(super) async fn accept_issue_publication(
        &mut self,
        effect: Effect,
        visit: &Visit,
    ) -> Result<()> {
        let digest = effect
            .publication
            .ok_or("missing issue artifact evidence")?
            .map_err(|error| {
                format!("{error}; durable issue result retained, reopen to retry local publication")
            })?;
        let result = self
            .store
            .acknowledge_issue_artifact(&effect.key.operation, &digest)
            .await;
        self.issue_commit(result)?;
        let completion = self
            .store
            .view()
            .issues
            .results
            .get(&effect.key.operation)
            .ok_or("missing durable issue result")?
            .completion()?;
        self.observation(Observation {
            key: effect.key,
            visit: visit.id.clone(),
            epoch: effect.epoch,
            completion,
        })
        .await?;
        Ok(())
    }
    pub(super) fn spawn_issue_effect(&mut self, visit: &Visit, purpose: Purpose) -> Result<bool> {
        if !matches!(
            self.header.graph().node(&visit.node),
            Some(Node::Issue { .. })
        ) {
            return Ok(false);
        }
        let key = self.key(visit)?;
        if self.has_task(&key) {
            return Ok(true);
        }
        let result = self.store.view().issues.results.get(&key.operation);
        if result.is_some() {
            self.executor.issue_result_recorded(&key);
        }
        if let Some(result) = result
            && result.artifact.is_some()
        {
            // A storage/publication failure has already frozen this controller.
            // Do not launch another filesystem job as a pretend suspension.
            if self.problem.is_none() {
                self.spawn_issue_publication(visit, result.clone())?;
            }
            return Ok(true);
        }
        let completion = result.map(|r| r.completion()).transpose()?;
        let record = self
            .store
            .view()
            .issues
            .operations
            .get(&key.operation)
            .cloned();
        if completion.is_none()
            && purpose == Purpose::Start
            && record
                .as_ref()
                .is_some_and(|r| r.stage == IssueSendStage::Prepared)
        {
            let prepared = record.map(|r| r.prepared);
            let binding = prepared.as_ref().and_then(|p| p.binding_snapshot.clone());
            self.spawn_preparation(visit.clone(), prepared, binding)?;
            return Ok(true);
        }
        let executor = self.executor.clone();
        let epoch = self.state.epoch;
        let visit_id = visit.id.clone();
        let effect_key = key.clone();
        let abort = self.tasks.spawn(async move {
            let result = if let Some(completion) = completion {
                Ok(Evidence::Completed(completion))
            } else if let Some(record) = record {
                if record.stage == IssueSendStage::Prepared {
                    Ok(Evidence::NeverStarted)
                } else if purpose == Purpose::Suspend {
                    executor.suspend_issue(record.prepared).await
                } else {
                    executor.inspect_issue(record.prepared).await
                }
            } else {
                Ok(Evidence::Unknown(
                    "issue operation has no durable evidence".into(),
                ))
            };
            Effect {
                key: effect_key,
                visit: visit_id,
                epoch,
                purpose,
                result,
                preparation: None,
                publication: None,
            }
        });
        self.slots.insert(
            abort.id(),
            Slot {
                key,
                purpose,
                abort,
                token: None,
            },
        );
        Ok(true)
    }
}
