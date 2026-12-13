//! Fake-only library construction/recovery example. No tracker tools, network,
//! agent adapters, environment credentials, task selection, or real mutations.
use agentic_delivery_manager::{
    issues::*,
    load_factory,
    run_store::RunStore,
    runner::{
        Handle, Options, Runner, Status,
        fakes::{FakeContexts, ManualClock},
        issue_bindings::*,
        issue_execution::*,
        issue_files::DirectoryWorkspace,
        issue_reconciliation::IssueReconciliation,
        issue_records::*,
        issue_results::*,
        ports::*,
        records::*,
    },
};
use cap_std::{ambient_authority, fs::Dir};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
const FAKE_CREDENTIAL: &str = "only-a-fake-example-value";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(
        &self,
        reference: &CredentialReference,
    ) -> std::result::Result<Secret, CredentialError> {
        if reference.name() != "ADM_GITHUB_TOKEN" {
            return Err(CredentialError {
                kind: CredentialErrorKind::NotConfigured,
                reference: Some(reference.name().into()),
            });
        }
        Secret::new(FAKE_CREDENTIAL.into()) // Never inspect the host environment.
    }
}
struct ProposalBinding {
    proposal: ProposalId,
    issue: IssueRef,
}
impl IssueBindingPort for ProposalBinding {
    fn lookup(&self, a: &IssueBindingActivation) -> Result<Option<IssueRef>> {
        Ok(
            (a.target_context == agentic_delivery_manager::model::Context::Proposal
                && a.context.proposal == self.proposal
                && a.connection == self.issue.connection)
                .then(|| self.issue.clone()),
        )
    }
}
fn issue_ref(number: u64) -> IssueRef {
    IssueRef {
        connection: "primary".into(),
        provider: Provider::Github,
        scope: IssueScope::Repository {
            owner: "example".into(),
            repository: "project".into(),
        },
        native: NativeIssueId::Number {
            number,
            api_id: None,
        },
    }
}
#[derive(Clone)]
struct ServiceReceipt {
    prepared: PreparedIssueRequest,
    result: IssueResult,
}
#[derive(Default)]
struct FakeService {
    calls: Mutex<Vec<Operation>>,
    receipt: Mutex<Option<ServiceReceipt>>,
}
impl IssueExecutor for FakeService {
    fn execute<'a>(
        &'a self,
        prepared: &'a PreparedIssueRequest,
        _: &'a TrackerConnection,
        _: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.calls
                .lock()
                .map_err(|_| "fake call ledger unavailable")?
                .push(prepared.request.action.operation());
            let data = match &prepared.request.action {
                IssueAction::List { .. } => ResultData::Issues(Page {
                    items: vec![IssueRecord {
                        reference: issue_ref(23),
                        title: "Fixture candidate; not the bound proposal".into(),
                        description: None,
                        status: NativeStatus {
                            id: None,
                            name: Some("open".into()),
                        },
                        labels: vec![],
                        assignees: vec![],
                        provider_data: BTreeMap::new(),
                    }],
                    continuation: None,
                    completeness: Completeness::Complete,
                }),
                IssueAction::CommentAdd { issue, body } => {
                    if *issue != issue_ref(12) {
                        return Err("explicit proposal binding changed".into());
                    }
                    ResultData::Comment(Comment {
                        issue: issue.clone(),
                        id: Some("fixture-comment-1".into()),
                        body: body.clone(),
                        author: None,
                        created_at: None,
                        system: false,
                    })
                }
                _ => {
                    return Err(
                        "this fake example only executes its declared list/comment operations"
                            .into(),
                    );
                }
            };
            let result = IssueResult {
                schema_version: 1,
                operation: prepared.request.action.operation(),
                outcome: Outcome::Succeeded,
                error: None,
                data,
            };
            if matches!(prepared.request.action, IssueAction::CommentAdd { .. }) {
                // Simulate a service that completed and stopped, but lost its response.
                // Retain correlated evidence separately; matching current issue fields alone
                // would not be sufficient and the runner must not replay this comment.
                *self
                    .receipt
                    .lock()
                    .map_err(|_| "fake receipt ledger unavailable")? = Some(ServiceReceipt {
                    prepared: prepared.clone(),
                    result,
                });
                Ok(IssueCallOutcome::Uncertain {
                    reason: "fixture lost the comment acknowledgement".into(),
                })
            } else {
                Ok(IssueCallOutcome::Confirmed {
                    result: Box::new(result),
                    external_started: true,
                })
            }
        })
    }
}
async fn wait(handle: &mut Handle, predicate: impl Fn(&Status) -> bool) -> Result<Status> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let status = handle.status();
            if let Some(problem) = status.problem {
                return Err(problem);
            }
            if status.ready && predicate(&status) {
                return Ok(status);
            }
            handle.changed().await?;
        }
    })
    .await
    .map_err(|_| "fake example timed out")?
}
fn start(
    store: RunStore,
    mux: Arc<IssueExecutionMux>,
) -> Result<(Handle, tokio::task::JoinHandle<Result<()>>)> {
    Runner::spawn(
        store,
        mux,
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
}
async fn run_demo() -> Result<()> {
    // Disposable roots are appropriate here only because ALL work is fake. Real
    // embeddings must protect and retain their explicit state/workspace roots.
    let state = tempfile::tempdir().map_err(|_| "cannot create fake state root")?;
    let workspace = tempfile::tempdir().map_err(|_| "cannot create fake workspace root")?;
    let factory =
        load_factory(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/issue-workflow"))
            .map_err(|_| "cannot load offline example")?;
    let header = FrozenRun::new(
        factory,
        "explicit-issue-review",
        RunId::new("fake-example")?,
        ProposalId::new("opaque-proposal-not-12")?,
        "fake-project",
        "fake-environment",
    )?;
    let service = Arc::new(FakeService::default());
    let directory = Dir::open_ambient_dir(workspace.path(), ambient_authority())
        .map_err(|_| "cannot select fake workspace directory")?;
    let mux = Arc::new(
        IssueExecutionMux::new(service.clone(), None)
            .with_credentials(Arc::new(Credentials))
            .with_bindings(Arc::new(ProposalBinding {
                proposal: header.proposal.clone(),
                issue: issue_ref(12),
            }))
            .with_workspace(Arc::new(DirectoryWorkspace::new(directory, 2)?)),
    );
    let store = RunStore::create(state.path(), header.clone()).await?;
    let (mut handle, task) = start(store, mux.clone())?;
    let question = wait(&mut handle, |s| !s.view.state.questions.is_empty()).await?;
    let query = question
        .view
        .issues
        .results
        .values()
        .next()
        .ok_or("missing query receipt")?;
    let query_artifact = query.artifact.as_ref().ok_or("missing query artifact")?;
    if std::fs::read(workspace.path().join(&query_artifact.path))
        .map_err(|_| "cannot read query artifact")?
        != query.bytes()?
    {
        return Err("query artifact changed".into());
    }
    let question = question
        .view
        .state
        .questions
        .values()
        .next()
        .ok_or("missing human gateway")?;
    // This is a scripted fixture choice, not an ADM task-selection policy.
    handle
        .control(Control::Choice(HumanChoice {
            run: header.run.clone(),
            question: question.id.clone(),
            visit: question.visit.clone(),
            choice: "record".into(),
        }))
        .await?;
    let uncertain = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
    })
    .await?;
    let operation = uncertain
        .view
        .state
        .uncertain
        .keys()
        .next()
        .ok_or("missing uncertain operation")?
        .clone();
    let inspected = RunStore::inspect_issue(state.path(), &header.run, &operation).await?;
    if inspected.result.is_some() || inspected.uncertainty.is_none() {
        return Err("lost response was incorrectly accepted".into());
    }
    if handle.shutdown().await.is_ok() {
        return Err("unknown remote effect cannot be a clean stop".into());
    }
    if task
        .await
        .map_err(|_| "fake controller join failed")?
        .is_ok()
    {
        return Err("uncertain shutdown unexpectedly succeeded".into());
    }

    // Explicit embedding-supplied attestation under the sole writer. A real
    // embedding must authorize its attester and establish attributable completion
    // AND quiescence; do not replace this with a title search or empty process list.
    let proof = service
        .receipt
        .lock()
        .map_err(|_| "fake evidence unavailable")?
        .clone()
        .ok_or("no retained service receipt")?;
    let mut store = RunStore::open(
        state.path(),
        &header.run,
        "fake-project",
        "fake-environment",
    )
    .await?;
    let prepared = store
        .view()
        .issues
        .operations
        .get(&operation)
        .ok_or("missing prepared comment")?
        .prepared
        .clone();
    if prepared != proof.prepared {
        return Err("retained service evidence belongs to another request".into());
    }
    let credential = Secret::new(FAKE_CREDENTIAL.into()).map_err(|_| "invalid fake credential")?;
    let redactor = CredentialRedactor::new([&credential]);
    store.reconcile_issue_result(IssueReconciliation {attribution:IssueAttribution::new(&prepared,store.view().state.epoch),expected_revision:store.view().state.revision,
  provenance:redactor.reason("Authorized fixture attester: retained comment receipt, original request identity, stopped service scope")?,quiescent:true,external_started:true,result:redactor.result(&proof.result)?}).await?;
    store.close().await?;
    let store = RunStore::open(
        state.path(),
        &header.run,
        "fake-project",
        "fake-environment",
    )
    .await?;
    let (mut handle, task) = start(store, mux)?;
    wait(&mut handle, |s| matches!(s.view.state.phase, Phase::Paused)).await?;
    handle.control(Control::Resume).await?;
    let done = wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await?;
    let calls = service
        .calls
        .lock()
        .map_err(|_| "fake call ledger unavailable")?
        .clone();
    if calls != [Operation::List, Operation::CommentAdd] {
        return Err("fake operation was replayed or an undeclared operation ran".into());
    }
    for result in done.view.issues.results.values() {
        let artifact = result.artifact.as_ref().ok_or("missing result artifact")?;
        if std::fs::read(workspace.path().join(&artifact.path))
            .map_err(|_| "missing published artifact")?
            != result.bytes()?
        {
            return Err("artifact does not match immutable receipt".into());
        }
    }
    if !done.view.state.sessions.is_empty() {
        return Err("example unexpectedly configured a harness session".into());
    }
    handle.shutdown().await?;
    task.await.map_err(|_| "fake controller join failed")??;
    println!(
        "Fake review completed: 2 issue calls, 2 artifacts; lost comment reconciled without replay."
    );
    Ok(())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    run_demo().await
}
#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn fake_library_example_executes_file_handoffs_bindings_and_explicit_reconciliation() {
        super::run_demo().await.unwrap();
    }
}
