use agentic_delivery_manager::{
    decisions::{ExecutionContext, TraversalCounts},
    issues::*,
    load_factory,
    run_store::{Archive, CommitFault, RunStore},
    runner::{issue_records::*, issue_results::*, records::*},
};
use std::{collections::BTreeMap, fs};
fn header(artifact: bool) -> FrozenRun {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(".adm/workflows")).unwrap();
    fs::write(root.path().join(".adm/project.toml"),"schema_version=2\nname='results'\n[issue_trackers.primary]\nprovider='github'\napi_base='https://api.github.com'\nrepository='example/project'\ncredential_env='TOKEN'\n").unwrap();
    let file = if artifact {
        ",result_file='handoffs/{run}/{token}/{visit}.json'"
    } else {
        ""
    };
    let routes = Operation::Create
        .outcomes()
        .into_iter()
        .map(|outcome| {
            format!(
                "route('create','{}','done',max_traversals=3)",
                outcome.as_str()
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    fs::write(root.path().join(".adm/workflows/main.py"),format!("from adm import workflow,issue,terminal,route\nworkflow('fixture','create',[issue('create',tracker='primary',operation='create',arguments={{'title':'Initial'}}{file}),terminal('done','Done','succeeded')],[{routes}])")).unwrap();
    FrozenRun::new(
        load_factory(root.path()).unwrap(),
        "fixture",
        RunId::new("run").unwrap(),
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
fn success(number: u64) -> IssueResult {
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
                    number,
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
fn safe(value: &IssueResult) -> SanitizedIssueResult {
    CredentialRedactor::new([]).result(value).unwrap()
}
async fn prepared(store: &mut RunStore) -> PreparedIssueRequest {
    let (state, request) = candidate(store);
    store.prepare_issue(state, request.clone()).await.unwrap();
    store.release_issue(&request.operation).await.unwrap();
    request
}
fn finish(store: &RunStore, op: &OperationId) -> (RunState, Archive) {
    let mut state = store.view().state.clone();
    let record = &store.view().issues.results[op];
    let mut visit = state.visits.remove(&record.receipt.visit).unwrap();
    let completion = record.completion().unwrap();
    visit.completion = Some(completion);
    visit.started = record.receipt.origin.external_started();
    visit.status = VisitStatus::Completed;
    let mut counts =
        TraversalCounts::restore(&state.counters, [store.view().header.graph()]).unwrap();
    counts
        .take(
            store.view().header.graph(),
            &visit.node,
            Some(record.receipt.result.outcome.as_str()),
            &ExecutionContext {
                run: store.view().header.run.as_str(),
                proposal: store.view().header.proposal.as_str(),
                task: None,
            },
        )
        .unwrap();
    state.counters = counts.records();
    let token = state.tokens.get_mut(&visit.token).unwrap();
    token.node = "done".into();
    token.position = TokenPosition::Ready;
    (
        state,
        Archive {
            visits: vec![visit],
            ..Archive::default()
        },
    )
}
const PROVIDER: IssueResultOrigin = IssueResultOrigin::Provider {
    external_started: true,
};
#[tokio::test]
async fn saved_create_result_precedes_publication_and_completion_and_duplicates_never_advance_twice()
 {
    let root = tempfile::tempdir().unwrap();
    let h = header(true);
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let request = prepared(&mut store).await;
    let op = &request.operation;
    let attribution = IssueAttribution::new(&request, store.view().state.epoch);
    store
        .record_issue_result(attribution.clone(), safe(&success(12)), PROVIDER)
        .await
        .unwrap();
    let revision = store.view().state.revision;
    let record = store.view().issues.results[op].clone();
    assert!(record.completion().is_err());
    assert!(store.view().state.counters.is_empty());
    assert!(store.release_issue(op).await.is_err());
    store
        .record_issue_result(attribution.clone(), safe(&success(12)), PROVIDER)
        .await
        .unwrap();
    assert_eq!(store.view().state.revision, revision);
    assert!(
        store
            .record_issue_result(attribution.clone(), safe(&success(13)), PROVIDER)
            .await
            .is_err()
    );
    assert!(store.acknowledge_issue_artifact(op, "wrong").await.is_err());
    let digest = record.fingerprint().unwrap();
    store.acknowledge_issue_artifact(op, &digest).await.unwrap();
    let (state, archive) = finish(&store, op);
    store.commit(state, archive, "completion").await.unwrap();
    assert_eq!(store.view().state.counters[0].count, 1);
    let revision = store.view().state.revision;
    store
        .record_issue_result(attribution, safe(&success(12)), PROVIDER)
        .await
        .unwrap();
    assert_eq!(store.view().state.revision, revision);
    let bytes = store.view().issues.results[op].bytes().unwrap();
    store.close().await.unwrap();
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(store.view().issues.results[op].bytes().unwrap(), bytes);
    assert!(store.view().state.visits.is_empty());
    assert_eq!(
        store.view().state.tokens.values().next().unwrap().node,
        "done"
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn first_result_cannot_be_published_or_completed_in_its_first_transaction() {
    for artifact in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let h = header(artifact);
        let mut store = RunStore::create(root.path(), h).await.unwrap();
        let request = prepared(&mut store).await;
        let v = &store.view().state.visits[&request.visit];
        let mut result = IssueResultRecord::new(
            &store.view().header,
            v,
            Some(&request),
            safe(&success(12)),
            PROVIDER,
        )
        .unwrap();
        if let Some(artifact) = &mut result.artifact {
            artifact.publication = IssuePublication::Published {
                digest: issue_digest(&result.receipt).unwrap(),
            };
        }
        let mut state = store.view().state.clone();
        let visit = state.visits.get_mut(&request.visit).unwrap();
        visit.completion = Some(result.completion().unwrap());
        visit.status = VisitStatus::Completed;
        visit.started = true;
        assert!(
            store
                .commit(
                    state,
                    Archive {
                        issue_results: vec![result],
                        ..Archive::default()
                    },
                    "too-early"
                )
                .await
                .is_err()
        );
        assert!(
            RunStore::inspect(root.path(), &store.view().header.run)
                .await
                .unwrap()
                .issues
                .results
                .is_empty()
        );
        store.close().await.unwrap();
    }
}
#[tokio::test]
async fn result_artifact_and_final_transition_faults_restore_complete_committed_stages() {
    for stage in ["result", "artifact", "completion"] {
        for fault in [
            CommitFault::Before,
            CommitFault::During,
            CommitFault::AfterCommit,
        ] {
            let root = tempfile::tempdir().unwrap();
            let h = header(true);
            let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
            let request = prepared(&mut store).await;
            let op = request.operation.clone();
            let attribution = IssueAttribution::new(&request, store.view().state.epoch);
            if stage != "result" {
                store
                    .record_issue_result(attribution.clone(), safe(&success(12)), PROVIDER)
                    .await
                    .unwrap();
            }
            if stage == "completion" {
                let digest = store.view().issues.results[&op].fingerprint().unwrap();
                store
                    .acknowledge_issue_artifact(&op, &digest)
                    .await
                    .unwrap();
            }
            store.failure_injector().next_commit(fault);
            let attempted = match stage {
                "result" => {
                    store
                        .record_issue_result(attribution, safe(&success(12)), PROVIDER)
                        .await
                }
                "artifact" => {
                    let digest = store.view().issues.results[&op].fingerprint().unwrap();
                    store.acknowledge_issue_artifact(&op, &digest).await
                }
                _ => {
                    let (state, archive) = finish(&store, &op);
                    store.commit(state, archive, "completion").await
                }
            };
            assert!(attempted.is_err());
            store.close().await.unwrap();
            let mut store = RunStore::open(root.path(), &h.run, "project", "environment")
                .await
                .unwrap();
            let committed = fault == CommitFault::AfterCommit;
            if stage == "result" && !committed {
                assert!(!store.view().issues.results.contains_key(&op));
            } else {
                let result = &store.view().issues.results[&op];
                assert_eq!(result.receipt.result, success(12));
                let published = matches!(
                    result.artifact.as_ref().unwrap().publication,
                    IssuePublication::Published { .. }
                );
                assert_eq!(
                    published,
                    stage == "completion" || stage == "artifact" && committed
                );
                if stage == "completion" && committed {
                    assert_eq!(store.view().state.counters[0].count, 1);
                    assert!(store.view().state.visits.is_empty());
                } else {
                    assert!(store.view().state.counters.is_empty());
                    assert_eq!(store.view().state.visits.len(), 1);
                }
            }
            assert!(store.release_issue(&op).await.is_err());
            store.close().await.unwrap();
        }
    }
}
#[tokio::test]
async fn local_preparation_failure_has_no_fabricated_request_or_external_start() {
    let root = tempfile::tempdir().unwrap();
    let h = header(true);
    let mut store = RunStore::create(root.path(), h).await.unwrap();
    let (state, request) = candidate(&store);
    let rejected = IssueResult {
        schema_version: 1,
        operation: Operation::Create,
        outcome: Outcome::Failed,
        data: ResultData::None,
        error: Some(IssueError {
            kind: ErrorKind::InvalidInput,
            code: None,
            message: "request JSON is invalid".into(),
        }),
    };
    store
        .record_issue_rejection(state, &request.visit, safe(&rejected))
        .await
        .unwrap();
    assert!(store.view().issues.operations.is_empty());
    assert!(store.release_issue(&request.operation).await.is_err());
    let record = &store.view().issues.results[&request.operation];
    assert_eq!(record.receipt.request_fingerprint, None);
    let digest = record.fingerprint().unwrap();
    store
        .acknowledge_issue_artifact(&request.operation, &digest)
        .await
        .unwrap();
    let (state, archive) = finish(&store, &request.operation);
    assert!(!archive.visits[0].started);
    store
        .commit(state, archive, "local-rejection-completed")
        .await
        .unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn foreign_or_stale_results_and_wrong_result_scope_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let h = header(false);
    let mut store = RunStore::create(root.path(), h).await.unwrap();
    let request = prepared(&mut store).await;
    let good = IssueAttribution::new(&request, store.view().state.epoch);
    let mut stale = good.clone();
    stale.epoch += 1;
    assert!(
        store
            .record_issue_result(stale, safe(&success(12)), PROVIDER)
            .await
            .is_err()
    );
    let mut foreign = good.clone();
    foreign.run = RunId::new("another").unwrap();
    assert!(
        store
            .record_issue_result(foreign, safe(&success(12)), PROVIDER)
            .await
            .is_err()
    );
    let mut wrong = success(12);
    if let ResultData::Issue(issue) = &mut wrong.data {
        issue.reference.scope = IssueScope::Repository {
            owner: "other".into(),
            repository: "repo".into(),
        };
    }
    assert!(
        store
            .record_issue_result(good, safe(&wrong), PROVIDER)
            .await
            .is_err()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn result_receipts_and_publication_evidence_are_immutable_even_through_low_level_commits() {
    let root = tempfile::tempdir().unwrap();
    let h = header(true);
    let mut store = RunStore::create(root.path(), h).await.unwrap();
    let request = prepared(&mut store).await;
    let op = &request.operation;
    store
        .record_issue_result(
            IssueAttribution::new(&request, store.view().state.epoch),
            safe(&success(12)),
            PROVIDER,
        )
        .await
        .unwrap();
    let old = store.view().issues.results[op].clone();
    let mut changed = old.clone();
    changed.receipt.redacted = true;
    assert!(
        store
            .commit(
                store.view().state.clone(),
                Archive {
                    issue_results: vec![changed],
                    ..Archive::default()
                },
                "rewrite-result"
            )
            .await
            .is_err()
    );
    let digest = old.fingerprint().unwrap();
    store.acknowledge_issue_artifact(op, &digest).await.unwrap();
    assert!(
        store
            .commit(
                store.view().state.clone(),
                Archive {
                    issue_results: vec![old],
                    ..Archive::default()
                },
                "reset-publication"
            )
            .await
            .is_err()
    );
    let (mut state, mut archive) = finish(&store, op);
    if let Some(Completion::Issue {
        result_fingerprint, ..
    }) = &mut archive.visits[0].completion
    {
        *result_fingerprint = "0".repeat(64);
    }
    assert!(
        store
            .commit(state.clone(), archive, "foreign-completion")
            .await
            .is_err()
    );
    assert!(store.view().state.counters.is_empty());
    state = store.view().state.clone();
    state.visits.get_mut(&request.visit).unwrap().started = true;
    state.visits.get_mut(&request.visit).unwrap().status = VisitStatus::Running;
    store
        .commit(state, Archive::default(), "known-start")
        .await
        .unwrap();
    store.close().await.unwrap();
}

#[tokio::test]
async fn provider_credential_echoes_never_enter_the_result_journal_or_projected_receipt_bytes() {
    let root = tempfile::tempdir().unwrap();
    let h = header(true);
    let mut store = RunStore::create(root.path(), h).await.unwrap();
    let request = prepared(&mut store).await;
    let secret = Secret::new("provider-echo-secret-0987654321".into()).unwrap();
    let mut response = success(12);
    if let ResultData::Issue(issue) = &mut response.data {
        issue.description = Some(secret.expose().into());
    }
    let sanitized = CredentialRedactor::new([&secret])
        .result(&response)
        .unwrap();
    store
        .record_issue_result(
            IssueAttribution::new(&request, store.view().state.epoch),
            sanitized,
            PROVIDER,
        )
        .await
        .unwrap();
    let record = &store.view().issues.results[&request.operation];
    assert!(record.receipt.redacted);
    assert!(
        !String::from_utf8(record.bytes().unwrap())
            .unwrap()
            .contains(secret.expose())
    );
    assert!(!format!("{:?}", store.view()).contains(secret.expose()));
    let directory = store.directory().to_path_buf();
    store.close().await.unwrap();
    for file in fs::read_dir(directory).unwrap() {
        let file = file.unwrap().path();
        if file.is_file() {
            assert!(
                !fs::read(file)
                    .unwrap()
                    .windows(secret.expose().len())
                    .any(|bytes| bytes == secret.expose().as_bytes())
            );
        }
    }
}
