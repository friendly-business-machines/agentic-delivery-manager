use agentic_delivery_manager::{
    issues::*,
    load_factory,
    run_store::{Archive, RunStore},
    runner::{issue_records::*, records::*},
};
use std::{collections::BTreeMap, path::Path};
fn header() -> FrozenRun {
    FrozenRun::new(
        load_factory(Path::new("examples/issue-workflow")).unwrap(),
        "explicit-issue-review",
        RunId::new("issue-store").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn visit(header: &FrozenRun, node: &str) -> Visit {
    Visit {
        id: VisitId::new("visit-2").unwrap(),
        ordinal: 2,
        token: TokenId::new("token-1").unwrap(),
        node: node.into(),
        context: VisitContext {
            proposal: header.proposal.clone(),
            task: None,
        },
        ancestry: vec![],
        lineage: vec![],
        operation: Some(OperationId::new("operation-3").unwrap()),
        question: None,
        session: None,
        status: VisitStatus::Intent,
        started: false,
        completion: None,
    }
}
fn list_request() -> IssueRequest {
    IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: IssueAction::List {
            query: IssueQuery {
                labels: vec!["needs-review".into()],
                page: PageRequest {
                    size: 20,
                    continuation: None,
                },
                ..Default::default()
            },
        },
    }
}
fn reference() -> IssueRef {
    IssueRef {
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
    }
}
#[test]
fn prepared_request_and_explicit_binding_records_are_attributable_and_fingerprinted() {
    let h = header();
    let v = visit(&h, "inspect_candidates");
    let prepared = PreparedIssueRequest::new(&h, &v, list_request(), None).unwrap();
    let restored: PreparedIssueRequest =
        serde_json::from_slice(&serde_json::to_vec(&prepared).unwrap()).unwrap();
    assert_eq!(restored, prepared);
    restored.validate(&h, &v).unwrap();
    let mut bad = prepared.clone();
    bad.request_fingerprint = "wrong".into();
    assert!(bad.validate(&h, &v).is_err());
    let mut bad = prepared.clone();
    bad.connection_fingerprint = "wrong".into();
    assert!(bad.validate(&h, &v).is_err());
    let mut bad = prepared;
    bad.request.action = IssueAction::List {
        query: IssueQuery::default(),
    };
    bad.request_fingerprint = issue_digest(&bad.request).unwrap();
    assert!(bad.validate(&h, &v).is_err());
    let v = visit(&h, "record_finding");
    let binding = IssueBindingRecord {
        token: v.token.clone(),
        context: v.context.clone(),
        proposal_issues: BTreeMap::from([("primary".into(), reference())]),
        task_issues: BTreeMap::new(),
    };
    binding.validate(&h).unwrap();
    let request = IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: IssueAction::CommentAdd {
            issue: reference(),
            body: "The workflow's review finding has been recorded.".into(),
        },
    };
    assert!(PreparedIssueRequest::new(&h, &v, request.clone(), None).is_err());
    let prepared = PreparedIssueRequest::new(&h, &v, request, Some(binding.clone())).unwrap();
    prepared.validate(&h, &v).unwrap();
    let mut foreign = binding;
    foreign.context.task = Some(TaskId::new("different-task").unwrap());
    let mut bad = prepared.clone();
    bad.binding_snapshot = Some(foreign);
    assert!(bad.validate(&h, &v).is_err());
    let mut bad = prepared;
    bad.run = RunId::new("other-run").unwrap();
    assert!(bad.validate(&h, &v).is_err());
}
#[test]
fn binding_records_cannot_smuggle_foreign_scopes_or_task_bindings_without_identity() {
    let h = header();
    let v = visit(&h, "record_finding");
    let mut binding = IssueBindingRecord {
        token: v.token,
        context: v.context,
        proposal_issues: BTreeMap::new(),
        task_issues: BTreeMap::from([("primary".into(), reference())]),
    };
    assert!(binding.validate(&h).is_err());
    binding.context.task = Some(TaskId::new("explicit-task").unwrap());
    binding.validate(&h).unwrap();
    let mut wrong = reference();
    wrong.connection = "different".into();
    binding.task_issues.insert("primary".into(), wrong);
    assert!(binding.validate(&h).is_err());
    let mut wrong = reference();
    wrong.scope = IssueScope::Repository {
        owner: "another".into(),
        repository: "project".into(),
    };
    binding.task_issues.insert("primary".into(), wrong);
    assert!(binding.validate(&h).is_err());
}
#[tokio::test]
async fn version_two_schema_has_its_own_journal_and_retains_writer_revision_guards() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let dir = store.directory().to_path_buf();
    let stale = store.view().state.clone();
    assert!(
        RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    let committed = store
        .commit(stale.clone(), Archive::default(), "checkpoint")
        .await
        .unwrap();
    assert!(
        store
            .commit(stale, Archive::default(), "stale")
            .await
            .is_err()
    );
    let inspected = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(inspected.state, committed);
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(dir.join("run.sqlite3")).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        2
    );
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('issue_operations','issue_bindings')",[],|r|r.get::<_,u32>(0)).unwrap(),2);
    drop(db);
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert!(store.view().state.epoch > committed.epoch);
    assert_eq!(store.view().header, h);
    store.close().await.unwrap();
}
#[tokio::test]
async fn factory_header_version_is_independent_of_store_version_and_incomplete_schemas_fail_closed()
{
    let root = tempfile::tempdir().unwrap();
    let h = FrozenRun::new(
        load_factory(Path::new("examples/proposal-factory")).unwrap(),
        "proposal-delivery",
        RunId::new("legacy").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    assert_eq!(h.format_version, 1);
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    assert_eq!(
        store.view().store_version,
        agentic_delivery_manager::run_store::CURRENT_STORE_VERSION
    );
    let dir = store.directory().to_path_buf();
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(dir.join("run.sqlite3")).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        agentic_delivery_manager::run_store::CURRENT_STORE_VERSION
    );
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('issue_operations','issue_bindings')",[],|r|r.get::<_,u32>(0)).unwrap(),0);
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().header,
        h
    );
    db.pragma_update(None, "user_version", 999).unwrap();
    assert!(RunStore::inspect(root.path(), &h.run).await.is_err());
    let h = header();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let dir = store.directory().to_path_buf();
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(dir.join("run.sqlite3")).unwrap();
    let before: Vec<u8> = db
        .query_row("SELECT data FROM frozen WHERE id=1", [], |r| r.get(0))
        .unwrap();
    db.execute_batch("DROP TABLE issue_bindings").unwrap();
    assert!(RunStore::inspect(root.path(), &h.run).await.is_err());
    let after: Vec<u8> = db
        .query_row("SELECT data FROM frozen WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, after);
}

fn candidate(store: &RunStore) -> (RunState, PreparedIssueRequest) {
    let mut state = store.view().state.clone();
    let (id, ordinal) = state.allocate("visit").unwrap();
    let (operation, _) = state.allocate("operation").unwrap();
    let mut visit = visit(&store.view().header, "inspect_candidates");
    visit.id = VisitId::new(id).unwrap();
    visit.ordinal = ordinal;
    visit.operation = Some(OperationId::new(operation).unwrap());
    state.tokens.get_mut(&visit.token).unwrap().position = TokenPosition::Visiting {
        visit: visit.id.clone(),
    };
    state.clean_checkpoint = false;
    state.visits.insert(visit.id.clone(), visit.clone());
    let request =
        PreparedIssueRequest::new(&store.view().header, &visit, list_request(), None).unwrap();
    (state, request)
}

#[tokio::test]
async fn prepared_intent_is_atomic_before_during_and_after_commit_failure() {
    use agentic_delivery_manager::run_store::CommitFault;
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let root = tempfile::tempdir().unwrap();
        let h = header();
        let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let (state, request) = candidate(&store);
        let operation = request.operation.clone();
        store.failure_injector().next_commit(fault);
        assert!(
            store
                .prepare_issue(state.clone(), request.clone())
                .await
                .is_err()
        );
        let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
        if fault == CommitFault::AfterCommit {
            assert_eq!(
                view.issues.operations[&operation].stage,
                IssueSendStage::Prepared
            );
            assert_eq!(view.issues.operations[&operation].prepared, request);
            assert!(store.prepare_issue(state, request.clone()).await.is_err()); // stale acknowledgement cannot overwrite
        } else {
            assert!(view.issues.operations.is_empty());
            assert!(view.state.visits.is_empty());
        }
        store.close().await.unwrap();
        let mut store = RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .unwrap();
        if fault == CommitFault::AfterCommit {
            let permit = store.release_issue(&operation).await.unwrap();
            assert_eq!(permit.prepared(), &request);
            assert!(store.release_issue(&operation).await.is_err());
        }
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn send_permit_requires_committed_boundary_and_lost_acknowledgement_never_releases_twice() {
    use agentic_delivery_manager::run_store::CommitFault;
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let root = tempfile::tempdir().unwrap();
        let h = header();
        let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
        let (state, request) = candidate(&store);
        let operation = request.operation.clone();
        assert!(store.release_issue(&operation).await.is_err());
        store.prepare_issue(state, request.clone()).await.unwrap();
        store.failure_injector().next_commit(fault);
        assert!(store.release_issue(&operation).await.is_err()); // no provider-send permit escaped
        let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
        let expected = if fault == CommitFault::AfterCommit {
            IssueSendStage::MayHaveStarted
        } else {
            IssueSendStage::Prepared
        };
        assert_eq!(view.issues.operations[&operation].stage, expected);
        if fault == CommitFault::AfterCommit {
            assert!(store.release_issue(&operation).await.is_err());
        }
        store.close().await.unwrap();
        let mut store = RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .unwrap();
        assert_eq!(store.view().issues.operations[&operation].stage, expected);
        if fault == CommitFault::AfterCommit {
            assert!(store.release_issue(&operation).await.is_err());
        } else {
            let permit = store.release_issue(&operation).await.unwrap();
            assert_eq!(permit.into_prepared(), request);
            assert!(store.release_issue(&operation).await.is_err());
        }
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn journal_rejects_mutable_requests_skipped_boundaries_and_unjournaled_visits() {
    use std::sync::Arc;
    let root = tempfile::tempdir().unwrap();
    let mut h = header();
    let factory = Arc::make_mut(&mut h.factory);
    if let agentic_delivery_manager::model::Node::Issue {
        arguments,
        request_file,
        ..
    } = &mut factory
        .workflows
        .get_mut("explicit-issue-review")
        .unwrap()
        .graph
        .nodes[0]
    {
        *arguments = None;
        *request_file = Some("runtime-query.json".into());
    }
    h.fingerprint = h.factory.fingerprint().unwrap();
    h.validate().unwrap();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let (state, request) = candidate(&store);
    let operation = request.operation.clone();
    assert!(
        store
            .commit(state.clone(), Archive::default(), "unjournaled")
            .await
            .is_err()
    );
    let prepared = IssueOperationRecord {
        prepared: request.clone(),
        stage: IssueSendStage::Prepared,
    };
    let released = IssueOperationRecord {
        stage: IssueSendStage::MayHaveStarted,
        ..prepared.clone()
    };
    assert!(
        store
            .commit(
                state.clone(),
                Archive {
                    issue_operations: vec![released.clone()],
                    ..Archive::default()
                },
                "skip-prepared"
            )
            .await
            .is_err()
    );
    assert!(
        store
            .commit(
                state.clone(),
                Archive {
                    issue_operations: vec![prepared.clone(), released],
                    ..Archive::default()
                },
                "merge-boundaries"
            )
            .await
            .is_err()
    );
    assert!(
        RunStore::inspect(root.path(), &h.run)
            .await
            .unwrap()
            .state
            .visits
            .is_empty()
    );
    store.prepare_issue(state, request.clone()).await.unwrap();
    let mut tampered = prepared.clone();
    if let IssueAction::List { query } = &mut tampered.prepared.request.action {
        query.text = Some("changed after intent".into());
    }
    tampered.prepared.request_fingerprint = issue_digest(&tampered.prepared.request).unwrap();
    assert!(
        store
            .commit(
                store.view().state.clone(),
                Archive {
                    issue_operations: vec![tampered],
                    ..Archive::default()
                },
                "rewrite-request"
            )
            .await
            .is_err()
    );
    store.release_issue(&operation).await.unwrap();
    assert!(
        store
            .commit(
                store.view().state.clone(),
                Archive {
                    issue_operations: vec![prepared],
                    ..Archive::default()
                },
                "reset-send"
            )
            .await
            .is_err()
    );
    let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(view.issues.operations[&operation].prepared, request);
    assert_eq!(
        view.issues.operations[&operation].stage,
        IssueSendStage::MayHaveStarted
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn corrupt_issue_journal_evidence_fails_inspection_without_repairing_or_resending() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let (state, request) = candidate(&store);
    store.prepare_issue(state, request).await.unwrap();
    let dir = store.directory().to_path_buf();
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(dir.join("run.sqlite3")).unwrap();
    let original: Vec<u8> = db
        .query_row("SELECT data FROM issue_operations", [], |r| r.get(0))
        .unwrap();
    let mut record: IssueOperationRecord = serde_json::from_slice(&original).unwrap();
    record.prepared.request_fingerprint = "corrupt".into();
    db.execute(
        "UPDATE issue_operations SET data=?",
        [serde_json::to_vec(&record).unwrap()],
    )
    .unwrap();
    assert!(RunStore::inspect(root.path(), &h.run).await.is_err());
    let after: Vec<u8> = db
        .query_row("SELECT data FROM issue_operations", [], |r| r.get(0))
        .unwrap();
    assert_ne!(original, after);
    assert_eq!(
        serde_json::from_slice::<IssueOperationRecord>(&after)
            .unwrap()
            .prepared
            .request_fingerprint,
        "corrupt"
    );
}
