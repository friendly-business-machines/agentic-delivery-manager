use agentic_delivery_manager::{
    issues::*,
    load_factory,
    model::Node,
    run_store::{Archive, CommitFault, RunStore},
    runner::{issue_reconciliation::*, issue_records::*, issue_results::*, records::*},
};
use std::{collections::BTreeMap, path::Path};
fn header() -> FrozenRun {
    let mut factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let workflow = &mut factory
        .workflows
        .get_mut("explicit-issue-review")
        .unwrap()
        .graph;
    if let Node::Issue {
        operation,
        arguments,
        ..
    } = &mut workflow.nodes[0]
    {
        *operation = Operation::Create;
        *arguments = Some(serde_json::from_value(serde_json::json!({"title":"Initial"})).unwrap());
    }
    workflow.routes.retain(|r| r.outcome != "empty");
    FrozenRun::new(
        factory,
        "explicit-issue-review",
        RunId::new("reconciliation").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn candidate(store: &RunStore) -> (RunState, PreparedIssueRequest) {
    let mut state = store.view().state.clone();
    let (id, ordinal) = state.allocate("visit").unwrap();
    let (operation, _) = state.allocate("operation").unwrap();
    let token = state.tokens.values().next().unwrap().clone();
    let visit = Visit {
        id: VisitId::new(id).unwrap(),
        ordinal,
        token: token.id.clone(),
        node: token.node,
        context: token.context,
        ancestry: token.ancestry,
        lineage: token.lineage,
        operation: Some(OperationId::new(operation).unwrap()),
        question: None,
        session: None,
        status: VisitStatus::Intent,
        started: false,
        completion: None,
    };
    state.tokens.get_mut(&visit.token).unwrap().position = TokenPosition::Visiting {
        visit: visit.id.clone(),
    };
    state.clean_checkpoint = false;
    let request = IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: IssueAction::Create {
            fields: CreateFields {
                title: "Initial".into(),
                description: None,
                status: None,
                labels: vec![],
                assignees: vec![],
                provider_fields: BTreeMap::new(),
            },
        },
    };
    let prepared = PreparedIssueRequest::new(&store.view().header, &visit, request, None).unwrap();
    state.visits.insert(visit.id.clone(), visit);
    (state, prepared)
}
fn result() -> IssueResult {
    IssueResult {
        schema_version: 1,
        operation: Operation::Create,
        outcome: Outcome::Succeeded,
        error: None,
        data: ResultData::Issue(Box::new(IssueRecord {
            reference: IssueRef {
                connection: "primary".into(),
                provider: Provider::Github,
                scope: IssueScope::Repository {
                    owner: "example".into(),
                    repository: "project".into(),
                },
                native: NativeIssueId::Number {
                    number: 12,
                    api_id: None,
                },
            },
            title: "Initial".into(),
            description: None,
            status: NativeStatus {
                id: None,
                name: Some("open".into()),
            },
            labels: vec![],
            assignees: vec![],
            provider_data: BTreeMap::new(),
        })),
    }
}
fn reason(text: &str) -> SanitizedIssueReason {
    CredentialRedactor::new([]).reason(text).unwrap()
}
fn evidence(store: &RunStore, request: &PreparedIssueRequest) -> IssueReconciliation {
    IssueReconciliation {
        attribution: IssueAttribution::new(request, store.view().state.epoch),
        expected_revision: store.view().state.revision,
        provenance: reason(
            "Operator checked attributable provider receipt R-12 and stopped original scope",
        ),
        quiescent: true,
        external_started: true,
        result: CredentialRedactor::new([]).result(&result()).unwrap(),
    }
}
async fn uncertain(store: &mut RunStore) -> PreparedIssueRequest {
    let (state, request) = candidate(store);
    store.prepare_issue(state, request.clone()).await.unwrap();
    store.release_issue(&request.operation).await.unwrap();
    store
        .mark_issue_uncertain(
            IssueAttribution::new(&request, store.view().state.epoch),
            store.view().state.revision,
            reason("response lost after send; effect unknown"),
        )
        .await
        .unwrap();
    request
}
#[tokio::test]
async fn offline_inspection_discloses_uncertainty_and_matching_title_never_authorizes_replay() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let request = uncertain(&mut store).await;
    let revision = store.view().state.revision;
    let view = RunStore::inspect_issue(root.path(), &h.run, &request.operation)
        .await
        .unwrap();
    assert_eq!(view.prepared.as_ref(), Some(&request));
    assert_eq!(view.send_stage, Some(IssueSendStage::MayHaveStarted));
    assert!(view.result.is_none());
    assert!(view.uncertainty.as_ref().unwrap().contains("unknown"));
    assert_eq!(view.revision, revision);
    assert!(view.reconciliation.is_empty());
    assert!(store.release_issue(&request.operation).await.is_err());
    let matching_remote_state = result(); // A read showing the same title is not an attributable earlier create receipt.
    assert!(matches!(matching_remote_state.data, ResultData::Issue(_)));
    assert!(store.view().issues.results.is_empty());
    assert!(store.release_issue(&request.operation).await.is_err());
    assert_eq!(
        RunStore::inspect(root.path(), &h.run)
            .await
            .unwrap()
            .state
            .revision,
        revision
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn explicit_guarded_attestation_retains_provenance_without_reevaluating_or_changing_request()
{
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let request = uncertain(&mut store).await;
    let before = store.view().state.revision;
    store
        .reconcile_issue_result(evidence(&store, &request))
        .await
        .unwrap();
    assert!(
        !store
            .view()
            .state
            .uncertain
            .contains_key(&request.operation)
    );
    let view = RunStore::inspect_issue(root.path(), &h.run, &request.operation)
        .await
        .unwrap();
    assert_eq!(view.prepared.as_ref(), Some(&request));
    assert_eq!(view.revision, before + 1);
    assert_eq!(view.reconciliation.len(), 1);
    assert_eq!(
        view.reconciliation[0].result_fingerprint,
        view.result.as_ref().unwrap().fingerprint().unwrap()
    );
    assert!(view.reconciliation[0].provenance.contains("R-12"));
    assert!(view.uncertainty.is_none());
    assert!(view.visit.completion.is_none());
    assert!(store.view().state.counters.is_empty());
    assert!(store.release_issue(&request.operation).await.is_err());
    let directory = store.directory().to_path_buf();
    store.close().await.unwrap();
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(
        store.view().issues.operations[&request.operation].prepared,
        request
    );
    assert_eq!(store.view().issues.reconciliation.len(), 1);
    assert_eq!(store.view().header.fingerprint, h.fingerprint);
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(directory.join("run.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM issue_reconciliation", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        1
    );
}
#[tokio::test]
async fn stale_foreign_nonquiescent_and_nonstarted_mutation_attestations_fail_without_side_effects()
{
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let request = uncertain(&mut store).await;
    for case in 0..7 {
        let mut proof = evidence(&store, &request);
        match case {
            0 => proof.expected_revision -= 1,
            1 => proof.attribution.epoch += 1,
            2 => proof.attribution.run = RunId::new("other").unwrap(),
            3 => proof.attribution.visit = VisitId::new("visit-999").unwrap(),
            4 => proof.quiescent = false,
            5 => proof.external_started = false,
            _ => proof.attribution.request_fingerprint = "wrong".into(),
        }
        let before = store.view().state.revision;
        assert!(store.reconcile_issue_result(proof).await.is_err());
        assert_eq!(store.view().state.revision, before);
        assert!(store.view().issues.results.is_empty());
        assert!(store.view().issues.reconciliation.is_empty());
    }
    let proof = evidence(&store, &request);
    store.close().await.unwrap();
    let mut store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert!(store.reconcile_issue_result(proof).await.is_err());
    store.close().await.unwrap();
}
#[tokio::test]
async fn result_and_reconciliation_provenance_commit_atomically_at_all_fault_boundaries() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let root = tempfile::tempdir().unwrap();
        let h = header();
        let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let request = uncertain(&mut store).await;
        let proof = evidence(&store, &request);
        store.failure_injector().next_commit(fault);
        assert!(store.reconcile_issue_result(proof).await.is_err());
        store.close().await.unwrap();
        let view = RunStore::inspect_issue(root.path(), &h.run, &request.operation)
            .await
            .unwrap();
        assert_eq!(view.result.is_some(), fault == CommitFault::AfterCommit);
        assert_eq!(
            view.reconciliation.len(),
            usize::from(fault == CommitFault::AfterCommit)
        );
        assert_eq!(
            view.uncertainty.is_none(),
            fault == CommitFault::AfterCommit
        );
        let mut store = RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .unwrap();
        assert!(store.release_issue(&request.operation).await.is_err());
        store.close().await.unwrap();
    }
}
#[tokio::test]
async fn unresolved_released_calls_cannot_be_hidden_by_paused_clock_or_a_reset_send_boundary() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h).await.unwrap();
    let (state, request) = candidate(&store);
    store.prepare_issue(state, request.clone()).await.unwrap();
    let mut paused = store.view().state.clone();
    paused.phase = Phase::Paused;
    paused.runtime.clock_paused = true;
    paused.administrative_hold = true;
    paused.visits.get_mut(&request.visit).unwrap().status = VisitStatus::Suspended;
    store
        .commit(paused, Archive::default(), "prepared-pause")
        .await
        .unwrap();
    assert!(store.release_issue(&request.operation).await.is_err());
    let mut running = store.view().state.clone();
    running.phase = Phase::Running;
    running.runtime.clock_paused = false;
    running.administrative_hold = false;
    running.visits.get_mut(&request.visit).unwrap().status = VisitStatus::Intent;
    store
        .commit(running, Archive::default(), "explicit-resume")
        .await
        .unwrap();
    store.release_issue(&request.operation).await.unwrap();
    let mut fabricated_pause = store.view().state.clone();
    fabricated_pause.phase = Phase::Paused;
    fabricated_pause.runtime.clock_paused = true;
    fabricated_pause
        .visits
        .get_mut(&request.visit)
        .unwrap()
        .status = VisitStatus::Suspended;
    assert!(
        store
            .commit(fabricated_pause, Archive::default(), "false-pause")
            .await
            .is_err()
    );
    store.close().await.unwrap();
}
#[test]
fn safe_reconciliation_reasons_are_bounded_and_do_not_retain_resolved_secrets() {
    let secret = Secret::new("reconciliation-token-012345".into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    let safe = redactor
        .reason(&format!("request failed with {}", secret.expose()))
        .unwrap();
    assert!(!safe.as_str().contains(secret.expose()));
    assert!(redactor.reason("").is_err());
    assert!(redactor.reason(&"x".repeat(64 * 1024 + 1)).is_err());
}
