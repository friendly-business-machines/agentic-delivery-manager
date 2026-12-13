//! Direct execution boundary tests; full workflow traces are in issue_runner.rs.
use agentic_delivery_manager::{
    issues::*,
    load_factory,
    model::Node,
    run_store::RunStore,
    runner::{issue_execution::*, issue_records::*, issue_results::*, ports::*, records::*},
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::mpsc;
const TOKEN: &str = "fake-issue-dispatch-token-0123456789";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new(TOKEN.into())
    }
}
struct HostileCredentialError;
impl CredentialPort for HostileCredentialError {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Err(CredentialError {
            kind: CredentialErrorKind::Missing,
            reference: Some(TOKEN.into()),
        })
    }
}
struct FakeIssues {
    calls: AtomicUsize,
    cancels: AtomicUsize,
    mode: u8,
}
impl IssueExecutor for FakeIssues {
    fn execute<'a>(
        &'a self,
        request: &'a PreparedIssueRequest,
        connection: &'a TrackerConnection,
        credential: Option<&'a Secret>,
    ) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(credential.unwrap().expose(), TOKEN);
            assert_eq!(request.request.action.operation(), Operation::Create);
            assert_eq!(
                connection.scope().unwrap(),
                IssueScope::Repository {
                    owner: "example".into(),
                    repository: "project".into()
                }
            );
            if self.mode == 1 {
                return Ok(IssueCallOutcome::Uncertain {
                    reason: format!("ack lost; credential {TOKEN}"),
                });
            }
            if self.mode == 2 {
                return Err(format!("unclassified raw error {TOKEN}"));
            }
            let result = IssueResult {
                schema_version: 1,
                operation: Operation::Create,
                outcome: Outcome::Succeeded,
                error: None,
                data: ResultData::Issue(Box::new(IssueRecord {
                    reference: IssueRef {
                        connection: "primary".into(),
                        provider: Provider::Github,
                        scope: connection.scope().unwrap(),
                        native: NativeIssueId::Number {
                            number: 12,
                            api_id: Some("1212".into()),
                        },
                    },
                    title: if self.mode == 4 {
                        "x".repeat(8 * 1024 * 1024 + 1)
                    } else {
                        format!("Created, provider echoed {TOKEN}")
                    },
                    description: None,
                    status: NativeStatus {
                        id: None,
                        name: Some("open".into()),
                    },
                    labels: vec![],
                    assignees: vec![],
                    provider_data: BTreeMap::new(),
                })),
            };
            if self.mode >= 5 {
                return Ok(IssueCallOutcome::Sanitized {
                    result: Box::new(
                        CredentialRedactor::new(credential.filter(|_| self.mode == 5))
                            .result(&result)
                            .unwrap(),
                    ),
                    external_started: true,
                });
            }
            Ok(IssueCallOutcome::Confirmed {
                result: Box::new(result),
                external_started: self.mode != 3,
            })
        })
    }
    fn cancel(&self, _: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.cancels.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
}
struct NoFallback(AtomicUsize);
impl NoFallback {
    fn reject(&self) -> ControlFuture {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err("unexpected ordinary executor fallback".into()) })
    }
}
impl ExecutionPort for NoFallback {
    fn start(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        self.reject()
    }
    fn reattach(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        self.reject()
    }
    fn inspect(&self, _: ExecutionControl) -> ControlFuture {
        self.reject()
    }
    fn suspend(&self, _: ExecutionControl) -> ControlFuture {
        self.reject()
    }
}
fn header() -> FrozenRun {
    let mut factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let graph = &mut factory
        .workflows
        .get_mut("explicit-issue-review")
        .unwrap()
        .graph;
    if let Node::Issue {
        operation,
        arguments,
        result_file,
        ..
    } = &mut graph.nodes[0]
    {
        *operation = Operation::Create;
        *arguments = Some(serde_json::from_value(serde_json::json!({"title":"Initial"})).unwrap());
        *result_file = None;
    }
    graph.routes.retain(|r| r.outcome != "empty");
    FrozenRun::new(
        factory,
        "explicit-issue-review",
        RunId::new("dispatch").unwrap(),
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
async fn dispatch(store: &mut RunStore) -> DispatchRequest {
    let (state, prepared) = candidate(store);
    let authorization = IssueAuthorization::resolve(
        &prepared.request,
        &store.view().header.factory.issue_trackers["primary"],
        &Credentials,
    )
    .unwrap();
    store.prepare_issue(state, prepared.clone()).await.unwrap();
    let permit = store.release_issue(&prepared.operation).await.unwrap();
    let visit = &store.view().state.visits[&prepared.visit];
    DispatchRequest {
        key: OperationKey {
            run: prepared.run.clone(),
            operation: prepared.operation.clone(),
        },
        visit: prepared.visit.clone(),
        epoch: store.view().state.epoch,
        node: visit.node.clone(),
        context: visit.context.clone(),
        lineage: visit.lineage.clone(),
        kind: RequestKind::Issue {
            dispatch: Box::new(IssueDispatch::new(permit, authorization).unwrap()),
        },
    }
}
#[tokio::test]
async fn explicit_issue_mux_without_command_adapters_consumes_cloned_dispatch_only_once() {
    for mode in [0, 5, 6] {
        let root = tempfile::tempdir().unwrap();
        let h = header();
        let mut store = RunStore::create(root.path(), h).await.unwrap();
        let native = Arc::new(FakeIssues {
            calls: AtomicUsize::new(0),
            cancels: AtomicUsize::new(0),
            mode,
        });
        let mux = IssueExecutionMux::new(native.clone(), None);
        let request = dispatch(&mut store).await;
        assert!(!format!("{request:?}").contains(TOKEN));
        assert!(
            serde_json::to_vec(&request.kind).is_err(),
            "a live send permit/credential must not enter the native adapter journal"
        );
        assert!(serde_json::from_str::<RequestKind>(r#"{"kind":"issue","dispatch":{}}"#).is_err());
        let RequestKind::Issue { dispatch } = &request.kind else {
            panic!()
        };
        let prepared = dispatch.prepared().clone();
        let (events, _) = mpsc::channel(1);
        let evidence = mux.start(request.clone(), events.clone()).await.unwrap();
        assert_eq!(
            mux.start(request.clone(), events.clone()).await.unwrap(),
            evidence
        );
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            mux.reattach(request.clone(), events.clone()).await.unwrap(),
            evidence
        );
        let Evidence::IssueCompleted {
            result,
            external_started,
        } = evidence
        else {
            panic!()
        };
        assert!(external_started);
        assert!(result.redacted());
        store
            .record_issue_result(
                IssueAttribution::new(&prepared, store.view().state.epoch),
                *result,
                IssueResultOrigin::Provider { external_started },
            )
            .await
            .unwrap();
        mux.issue_result_recorded(&request.key);
        assert!(mux.start(request, events).await.is_err());
        assert!(matches!(
            mux.inspect_issue(prepared).await.unwrap(),
            Evidence::Unknown(_)
        ));
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        let db = store.directory().join("run.sqlite3");
        store.close().await.unwrap();
        assert!(
            !std::fs::read(db)
                .unwrap()
                .windows(TOKEN.len())
                .any(|s| s == TOKEN.as_bytes())
        );
    }
}
#[tokio::test]
async fn uncertain_and_invalid_issue_evidence_is_safe_and_never_uses_a_delegate_or_retry() {
    for mode in 1..=4 {
        let root = tempfile::tempdir().unwrap();
        let mut store = RunStore::create(root.path(), header()).await.unwrap();
        let native = Arc::new(FakeIssues {
            calls: AtomicUsize::new(0),
            cancels: AtomicUsize::new(0),
            mode,
        });
        let delegate = Arc::new(NoFallback(AtomicUsize::new(0)));
        let mux = IssueExecutionMux::new(native.clone(), Some(delegate.clone()));
        let request = dispatch(&mut store).await;
        let RequestKind::Issue { dispatch } = &request.kind else {
            panic!()
        };
        let prepared = dispatch.prepared().clone();
        let (events, _) = mpsc::channel(1);
        let evidence = mux.start(request.clone(), events.clone()).await.unwrap();
        let Evidence::Unknown(reason) = &evidence else {
            panic!("expected uncertainty")
        };
        assert!(!reason.contains(TOKEN));
        assert_eq!(mux.start(request, events).await.unwrap(), evidence);
        assert!(matches!(
            mux.suspend_issue(prepared.clone()).await.unwrap(),
            Evidence::Unknown(_)
        ));
        mux.issue_result_recorded(&OperationKey {
            run: prepared.run.clone(),
            operation: prepared.operation.clone(),
        });
        assert!(matches!(
            mux.inspect_issue(prepared).await.unwrap(),
            Evidence::Unknown(_)
        ));
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(native.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(delegate.0.load(Ordering::SeqCst), 0);
        store.close().await.unwrap();
    }
}
#[tokio::test]
async fn authorization_precedes_persistence_and_is_bound_to_the_exact_request_and_destination() {
    let root = tempfile::tempdir().unwrap();
    let mut store = RunStore::create(root.path(), header()).await.unwrap();
    let (state, prepared) = candidate(&store);
    let connection = &store.view().header.factory.issue_trackers["primary"];
    assert!(IssueAuthorization::resolve(&prepared.request, connection, &NoCredentials).is_err());
    let error = IssueAuthorization::resolve(&prepared.request, connection, &HostileCredentialError)
        .unwrap_err();
    assert!(!error.contains(TOKEN));
    assert!(error.contains("ADM_GITHUB_TOKEN"));
    let mut secret_request = prepared.request.clone();
    let IssueAction::Create { fields } = &mut secret_request.action else {
        panic!()
    };
    fields.title = TOKEN.into();
    let error = IssueAuthorization::resolve(&secret_request, connection, &Credentials).unwrap_err();
    assert!(!error.contains(TOKEN));
    assert!(store.view().issues.operations.is_empty());
    let mut other = connection.clone();
    let TrackerConnection::Github { repository, .. } = &mut other else {
        panic!()
    };
    *repository = "elsewhere/repository".into();
    let wrong = IssueAuthorization::resolve(&prepared.request, &other, &Credentials).unwrap();
    store.prepare_issue(state, prepared.clone()).await.unwrap();
    let permit = store.release_issue(&prepared.operation).await.unwrap();
    assert!(IssueDispatch::new(permit, wrong).is_err());
    assert!(store.release_issue(&prepared.operation).await.is_err());
    store.close().await.unwrap();
}
#[tokio::test]
async fn ordinary_requests_are_delegated_only_when_an_executor_was_explicitly_supplied() {
    let root = tempfile::tempdir().unwrap();
    let mut store = RunStore::create(root.path(), header()).await.unwrap();
    let mut request = dispatch(&mut store).await;
    request.kind = RequestKind::Command {
        argv: vec!["not-executed".into()],
    };
    let native = Arc::new(FakeIssues {
        calls: AtomicUsize::new(0),
        cancels: AtomicUsize::new(0),
        mode: 0,
    });
    let (events, _) = mpsc::channel(1);
    let mux = IssueExecutionMux::new(native.clone(), None);
    assert!(mux.start(request.clone(), events.clone()).await.is_err());
    let delegate = Arc::new(NoFallback(AtomicUsize::new(0)));
    let mux = IssueExecutionMux::new(native.clone(), Some(delegate.clone()));
    assert!(
        mux.start(request, events)
            .await
            .unwrap_err()
            .contains("unexpected ordinary executor fallback")
    );
    assert_eq!(delegate.0.load(Ordering::SeqCst), 1);
    assert_eq!(native.calls.load(Ordering::SeqCst), 0);
    store.close().await.unwrap();
}
