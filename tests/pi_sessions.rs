#![cfg(unix)]
//! Controlled inert executor + real private files. No Pi/model/credentials and no
//! claim that these synthetic scope/terminal facts certify a deployment scope.
#[allow(dead_code)]
#[path = "support/protocol_fixture.rs"]
mod protocol;
use agentic_delivery_manager::{
    adapters::{
        contracts::*,
        journal::*,
        ledger::*,
        pi::{
            profile::*,
            sessions::{self, *},
        },
        receipts::*,
        scope::*,
    },
    load_factory,
    model::*,
    run_store::{CommitFault, RunStore},
    runner::{fakes::*, ports::*, records::*, *},
};
use std::{
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
struct MetadataPort {
    journal: Arc<AdapterJournal>,
    launch: LaunchBinding,
    fake: FakeExecutor,
    started: mpsc::Sender<DispatchRequest>,
}
impl ExecutionPort for MetadataPort {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            self.journal
                .prepare(request.clone(), self.launch.clone())
                .await?;
            let record =
                sessions::prepare(self.journal.clone(), request.key.clone(), request.epoch).await?;
            let scope = ScopeReference {
                version: 1,
                instance: "inert-session-fixture".into(),
                native_generation: format!("generation-{}", request.key.operation.as_str()),
                operation: request.key.clone(),
                request_digest: record.binding.request_digest().clone(),
            };
            self.journal
                .admit(request.key.clone(), request.epoch, scope.clone())
                .await?;
            let plan = &record.pi_session.as_ref().unwrap().plan;
            self.journal
                .accepted(
                    request.key.clone(),
                    request.epoch,
                    NativeBinding {
                        scope,
                        process: None,
                        session: Some(plan.native_id.clone()),
                        session_file: Some(plan.file()),
                        request_reference: Some(format!("rpc-{}", request.key.operation.as_str())),
                    },
                )
                .await?;
            let result = self.fake.start(request.clone(), events).await?;
            self.started
                .send(request)
                .await
                .map_err(|_| "session fixture closed")?;
            Ok(result)
        })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.fake.inspect(control)
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.fake.reattach(request, events)
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.fake.suspend(control)
    }
}
struct Test {
    root: tempfile::TempDir,
    journal: Arc<AdapterJournal>,
    port: Arc<MetadataPort>,
    handle: Handle,
    task: tokio::task::JoinHandle<Result<()>>,
    requests: mpsc::Receiver<DispatchRequest>,
}
impl Test {
    async fn new(policy: SessionPolicy, parallel: bool, same_task: bool) -> Self {
        Self::with_fault(policy, parallel, same_task, None).await
    }
    async fn with_fault(
        policy: SessionPolicy,
        parallel: bool,
        same_task: bool,
        fault: Option<(&str, CommitFault)>,
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        let agent = |id: &str| Node::Agent {
            id: id.into(),
            agent: "coordinator".into(),
            outcomes: vec!["again".into(), "done".into()],
            context: Context::Task,
            session: policy,
        };
        let mut nodes = vec![Node::Terminal {
            id: "done".into(),
            label: "Done".into(),
            result: TerminalResult::Succeeded,
        }];
        let mut routes = vec![];
        let entry = if parallel {
            nodes.extend([
                Node::Fork {
                    id: "fork".into(),
                    branches: vec!["left".into(), "right".into()],
                    join: "join".into(),
                },
                agent("left"),
                agent("right"),
                Node::Join {
                    id: "join".into(),
                    fork: "fork".into(),
                    next: "done".into(),
                },
            ]);
            for source in ["left", "right"] {
                for outcome in ["again", "done"] {
                    routes.push(Route {
                        source: source.into(),
                        outcome: outcome.into(),
                        target: "join".into(),
                        max_traversals: None,
                        limit_scope: None,
                        on_limit: None,
                    });
                }
            }
            "fork"
        } else {
            nodes.push(agent("work"));
            for (outcome, target) in [("again", "work"), ("done", "done")] {
                routes.push(Route {
                    source: "work".into(),
                    outcome: outcome.into(),
                    target: target.into(),
                    max_traversals: Some(3),
                    limit_scope: Some(Context::Proposal),
                    on_limit: None,
                });
            }
            "work"
        };
        let graph = Workflow {
            id: "sessions".into(),
            entry: entry.into(),
            nodes,
            routes,
            max_runtime_seconds: None,
            count_human_wait: false,
            on_runtime_limit: None,
            triggers: vec![],
            backlog: None,
        };
        factory.workflows.clear();
        factory.workflows.insert(
            "sessions".into(),
            SourcedWorkflow {
                source: "session-fixture".into(),
                graph,
            },
        );
        let header = FrozenRun::new(
            factory,
            "sessions",
            RunId::new("session-run").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let store = RunStore::create(root.path(), header.clone()).await.unwrap();
        let journal = Arc::new(
            AdapterJournal::create(
                root.path(),
                &header.run,
                "project",
                "environment",
                JournalLimits::default(),
            )
            .await
            .unwrap(),
        );
        let launch = LaunchBinding {
            version: 1,
            project: "project".into(),
            environment: "environment".into(),
            factory_fingerprint: Sha256Digest::try_from(header.fingerprint.clone()).unwrap(),
            directory: DirectoryBinding {
                path: root.path().to_owned(),
                identity: "working-directory".into(),
            },
            adapter: "pi".into(),
            profile: PROFILE_NAME.into(),
            executable: ExecutableBinding {
                path: root.path().join("not-installed-pi"),
                content: Sha256Digest::bytes(b"inert fixture"),
                version: NATIVE_VERSION.into(),
            },
            model: Some(ModelBinding {
                provider: "provider".into(),
                model: "model".into(),
            }),
            tools: ["read".into()].into(),
            authority: "authority".into(),
            scope_profile: "inert-fixture-only".into(),
            credential_reference: Some("not-resolved".into()),
            environment_reference: "not-resolved".into(),
        };
        let contexts = FakeContexts::default();
        contexts.bind("work", vec![], Some(TaskId::new("explicit-task").unwrap()));
        for node in ["left", "right"] {
            contexts.bind(
                node,
                vec![Branch {
                    fork: "fork".into(),
                    entry: node.into(),
                }],
                Some(TaskId::new(if same_task { "same-task" } else { node }).unwrap()),
            );
        }
        let (started, requests) = mpsc::channel(16);
        let port = Arc::new(MetadataPort {
            journal: journal.clone(),
            launch,
            fake: FakeExecutor::default(),
            started,
        });
        port.fake.register_run(header.run.clone());
        if let Some((kind, fault)) = fault {
            journal.failure_injector().next_transition(kind, fault);
        }
        let (handle, task) = Runner::spawn(
            store,
            port.clone(),
            Arc::new(contexts),
            Arc::new(ManualClock::default()),
            Options::default(),
        )
        .unwrap();
        Self {
            root,
            journal,
            port,
            handle,
            task,
            requests,
        }
    }
    async fn next(&mut self) -> DispatchRequest {
        tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .expect("no session request")
            .unwrap()
    }
    async fn record(&self, request: &DispatchRequest) -> OperationRecord {
        self.journal.snapshot().await.unwrap().operations[&request.key.operation].clone()
    }
    async fn complete(&self, request: &DispatchRequest, outcome: &str) {
        let record = self.record(request).await;
        let proof = CompletionProof {
            scope: ScopeObservation {
                scope: record.scope.clone().unwrap(),
                state: ScopeState::Quiescent { continuable: false },
            },
            terminal: NativeTerminal::AgentSettled {
                request_reference: record
                    .native
                    .as_ref()
                    .unwrap()
                    .request_reference
                    .clone()
                    .unwrap(),
                aborted: false,
            },
        };
        let completion = Completion::Agent {
            outcome: outcome.into(),
        };
        let record = self
            .journal
            .complete(
                request.key.clone(),
                request.epoch,
                completion.clone(),
                proof,
            )
            .await
            .unwrap();
        sessions::checkpoint(self.journal.clone(), record)
            .await
            .unwrap();
        let ack = self
            .port
            .fake
            .complete(&request.key, completion)
            .await
            .unwrap();
        self.journal
            .acknowledge(request.key.clone(), request.epoch, ack)
            .await
            .unwrap();
    }
    async fn close(self) {
        self.finish(true).await;
    }
    async fn finish(self, clean: bool) {
        let result = tokio::time::timeout(Duration::from_secs(5), self.handle.shutdown())
            .await
            .unwrap();
        let task = self.task.await.unwrap();
        assert_eq!(result.is_ok(), clean, "{result:?}");
        assert_eq!(task.is_ok(), clean, "{task:?}");
        drop(self.handle);
        drop(self.port);
        Arc::try_unwrap(self.journal)
            .ok()
            .expect("session journal leaked")
            .close()
            .await
            .unwrap();
    }
}
async fn retained_initial(t: &Test, request: &DispatchRequest) -> OperationRecord {
    use agentic_delivery_manager::adapters::inputs::*;
    let record = t.record(request).await;
    let reference = record
        .native
        .as_ref()
        .unwrap()
        .request_reference
        .clone()
        .unwrap();
    let message =
        agentic_delivery_manager::adapters::pi::prompt::PromptMessage::render(request, 1024 * 1024)
            .unwrap()
            .into_text();
    let mut frame=serde_json::to_vec(&serde_json::json!({"id":reference,"type":"prompt","message":message,"streamingBehavior":"followUp"})).unwrap();
    frame.push(b'\n');
    t.journal
        .admit_input(
            request.key.clone(),
            request.epoch,
            NativeInput {
                version: 1,
                reference: reference.clone(),
                scope: record.scope.clone().unwrap(),
                payload: Sha256Digest::bytes(&frame),
                history_cursor: None,
                observed: false,
                state: InputState::Admitting,
            },
        )
        .await
        .unwrap();
    t.journal
        .input_status(
            request.key.clone(),
            request.epoch,
            reference.clone(),
            record.scope.clone().unwrap(),
            InputState::Accepted {
                disposition: InputAcceptance::Started,
            },
        )
        .await
        .unwrap();
    t.journal
        .input_observed(
            request.key.clone(),
            request.epoch,
            reference,
            record.scope.clone().unwrap(),
        )
        .await
        .unwrap();
    let entry = serde_json::json!({"type":"message","id":"original-input","parentId":null,"timestamp":"2026-12-12T00:00:00.000Z","message":{"role":"user","content":message,"timestamp":1}});
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(record.pi_session.as_ref().unwrap().plan.file())
        .unwrap();
    writeln!(file, "{entry}").unwrap();
    file.sync_all().unwrap();
    t.record(request).await
}
#[tokio::test]
async fn an_explicit_continuation_preserves_identity_and_never_replays_initial_input() {
    use agentic_delivery_manager::adapters::{
        lifecycle::*,
        pi::{
            control::PiNativeControl,
            turn::{self, TurnConfig},
        },
        transport::*,
    };
    let mut t = Test::new(SessionPolicy::Fresh, false, false).await;
    let request = t.next().await;
    let original = retained_initial(&t, &request).await;
    let control = PiNativeControl::new(4, Duration::from_secs(1)).unwrap();
    let (peer, _events, owner) = protocol::attached_scope(
        TransportOptions::default(),
        "control-good",
        original.scope.clone(),
    );
    let expected = original
        .pi_session
        .as_ref()
        .unwrap()
        .plan
        .expectation(&original.launch)
        .unwrap();
    control
        .register(
            original.clone(),
            Arc::new(request.clone()),
            peer.clone(),
            expected,
            InputGate::new(),
        )
        .await
        .unwrap();
    peer.request(serde_json::json!({"type":"eof"}))
        .await
        .unwrap_err();
    peer.exited().await.unwrap();
    let native = control.cancel(original.clone()).await.unwrap();
    assert_eq!(native.state, NativeState::Idle { continuable: true });
    let stopped = t
        .journal
        .stopped(
            request.key.clone(),
            request.epoch,
            StopProof {
                scope: ScopeObservation {
                    scope: original.scope.clone().unwrap(),
                    state: ScopeState::Quiescent { continuable: true },
                },
                native,
            },
        )
        .await
        .unwrap();
    let stopped = sessions::checkpoint(t.journal.clone(), stopped)
        .await
        .unwrap();
    let deferred = control.cancel(stopped.clone());
    control.forget_closed(&stopped).unwrap();
    assert_eq!(
        control.inspect(stopped.clone()).await.unwrap().state,
        NativeState::Idle { continuable: true },
        "released native slots retain verified stop facts, not session-file inference"
    );
    let mut scope = original.scope.clone().unwrap();
    scope.instance = "continuation-1".into();
    scope.native_generation = "continuation-child-1".into();
    let continued = t
        .journal
        .admit_continuation(
            request.key.clone(),
            request.epoch,
            stopped.revision,
            scope.clone(),
        )
        .await
        .unwrap();
    assert_eq!(continued.binding, original.binding);
    assert_eq!(
        continued.pi_session.as_ref().unwrap().plan,
        original.pi_session.as_ref().unwrap().plan
    );
    assert_eq!(continued.initial_input, original.initial_input);
    assert_eq!(continued.version, 2);
    let (peer, events, next_owner) = protocol::attached_scope(
        TransportOptions::default(),
        "turn-json",
        Some(scope.clone()),
    );
    let plan = &continued.pi_session.as_ref().unwrap().plan;
    let native = NativeBinding {
        scope,
        process: None,
        session: Some(plan.native_id.clone()),
        session_file: Some(plan.file()),
        request_reference: None,
    };
    let config = TurnConfig {
        request: request.clone(),
        record: continued,
        journal: t.journal.clone(),
        native,
        history_cursor: Some("original-input".into()),
        prompt_bytes: 1024 * 1024,
        admission: InputGate::new(),
    };
    let (mut client, turn) = turn::start(config, peer.clone(), events).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !client.snapshot().observed_input {
            client.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    peer.control(serde_json::json!({"type":"release_acceptance"}))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while client.snapshot().candidate().is_none() {
            client.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    let record = t.record(&request).await;
    assert!(record.current_input().is_some());
    assert!(
        t.journal
            .report_input(
                request.key.clone(),
                record.initial_input.as_ref().unwrap().identity(),
                None
            )
            .await
            .is_err(),
        "late original-generation facts cannot mutate a continuation"
    );
    assert_eq!(t.record(&request).await, record);
    assert_ne!(
        record.current_input().unwrap().payload,
        record.initial_input.as_ref().unwrap().payload
    );
    let candidate = agentic_delivery_manager::adapters::pi::result::OutcomeCandidate::parse(
        &request,
        &record,
        &client.snapshot(),
    )
    .unwrap();
    candidate
        .settle(
            &record,
            &client.snapshot(),
            ScopeObservation {
                scope: peer.scope().clone(),
                state: ScopeState::Quiescent { continuable: true },
            },
        )
        .unwrap();
    deferred.await.unwrap(); // bound to the reaped old child, never this new pipe
    assert_eq!(
        peer.request(serde_json::json!({"type":"prompt_count"}))
            .await
            .unwrap()["data"]["count"],
        1
    );
    assert_eq!(
        peer.request(serde_json::json!({"type":"control_counts"}))
            .await
            .unwrap()["data"]["abort"],
        0
    );
    assert!(
        t.journal
            .admit_continuation(
                request.key.clone(),
                request.epoch,
                stopped.revision,
                peer.scope().clone()
            )
            .await
            .is_err(),
        "an admitted continuation cannot be retried"
    );
    turn.close().await;
    next_owner.close().await.unwrap();
    owner.close().await.unwrap();
    drop(control);
    t.close().await;
}
#[tokio::test]
async fn lost_continuation_acceptance_is_retained_and_never_resubmitted() {
    use agentic_delivery_manager::adapters::{
        inputs::InputState,
        lifecycle::*,
        pi::turn::{self, TurnConfig},
        transport::*,
    };
    let mut t = Test::new(SessionPolicy::Fresh, false, false).await;
    let request = t.next().await;
    let original = retained_initial(&t, &request).await;
    let proof = StopProof {
        scope: ScopeObservation {
            scope: original.scope.clone().unwrap(),
            state: ScopeState::Quiescent { continuable: true },
        },
        native: NativeCheckpoint {
            binding: original.binding.clone(),
            native: original.native.clone(),
            state: NativeState::Idle { continuable: true },
        },
    };
    let stopped = t
        .journal
        .stopped(request.key.clone(), request.epoch, proof)
        .await
        .unwrap();
    let stopped = sessions::checkpoint(t.journal.clone(), stopped)
        .await
        .unwrap();
    let mut scope = original.scope.clone().unwrap();
    scope.instance = "lost-continuation".into();
    scope.native_generation = "lost-generation".into();
    let record = t
        .journal
        .admit_continuation(
            request.key.clone(),
            request.epoch,
            stopped.revision,
            scope.clone(),
        )
        .await
        .unwrap();
    let plan = &record.pi_session.as_ref().unwrap().plan;
    let native = NativeBinding {
        scope: scope.clone(),
        process: None,
        session: Some(plan.native_id.clone()),
        session_file: Some(plan.file()),
        request_reference: None,
    };
    let config = TurnConfig {
        request: request.clone(),
        record,
        journal: t.journal.clone(),
        native: native.clone(),
        history_cursor: Some("original-input".into()),
        prompt_bytes: 1024 * 1024,
        admission: InputGate::new(),
    };
    let (peer, events, owner) = protocol::attached_scope(
        TransportOptions::default(),
        "turn-json",
        Some(scope.clone()),
    );
    let (mut client, turn) = turn::start(config, peer.clone(), events).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !client.snapshot().observed_input {
            client.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(
        peer.request(serde_json::json!({"type":"eof"}))
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while !matches!(
            t.record(&request).await.current_input().unwrap().state,
            InputState::Unknown { .. }
        ) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let uncertain = t.record(&request).await;
    let bound = uncertain.current_input().cloned();
    assert!(
        t.journal
            .admit_continuation(
                request.key.clone(),
                request.epoch,
                uncertain.revision,
                scope.clone()
            )
            .await
            .is_err()
    );
    let (replay, events, replay_owner) =
        protocol::attached_scope(TransportOptions::default(), "turn-json", Some(scope));
    let config = TurnConfig {
        request: request.clone(),
        record: uncertain,
        journal: t.journal.clone(),
        native,
        history_cursor: Some("original-input".into()),
        prompt_bytes: 1024 * 1024,
        admission: InputGate::new(),
    };
    assert!(turn::start(config, replay.clone(), events).await.is_err());
    assert_eq!(
        replay
            .request(serde_json::json!({"type":"prompt_count"}))
            .await
            .unwrap()["data"]["count"],
        0
    );
    assert_eq!(t.record(&request).await.current_input(), bound.as_ref());
    replay_owner.close().await.unwrap();
    turn.close().await;
    owner.close().await.unwrap();
    let root = std::mem::replace(&mut t.root, tempfile::tempdir().unwrap());
    t.close().await;
    let store = RunStore::open(root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    let journal = AdapterJournal::open(root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    let snapshot = journal.snapshot().await.unwrap();
    let restored = &snapshot.operations[&request.key.operation];
    assert_eq!(restored.version, 2);
    assert_eq!(restored.continuations.len(), 1);
    assert_eq!(restored.current_input(), bound.as_ref());
    journal.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn retained_input_proof_rejects_unrelated_or_foreign_branch_history() {
    let mut t = Test::new(SessionPolicy::Fresh, false, false).await;
    let request = t.next().await;
    let record = retained_initial(&t, &request).await;
    assert!(sessions::inspect_retained_input(&record).await.is_ok());
    append(
        &record.pi_session.as_ref().unwrap().plan,
        "foreign-user",
        None,
    );
    assert!(sessions::inspect_retained_input(&record).await.is_err());
    t.close().await;
}
#[tokio::test]
async fn native_exit_and_a_valid_owned_header_do_not_prove_pi_continuation() {
    use agentic_delivery_manager::adapters::{
        lifecycle::{NativeControl, NativeState},
        pi::control::PiNativeControl,
        transport::*,
    };
    let mut t = Test::new(SessionPolicy::Fresh, false, false).await;
    let request = t.next().await;
    let record = t.record(&request).await;
    let lease = record.pi_session.as_ref().unwrap();
    let seal = inspect_history(&record, HistoryLimits::default())
        .await
        .unwrap();
    assert_eq!(seal.entries, 0, "header-only session fixture");
    assert!(record.initial_input.is_none());
    let expected = lease.plan.expectation(&record.launch).unwrap();
    let (peer, _events, owner) = protocol::attached_scope(
        TransportOptions::default(),
        "control-good",
        record.scope.clone(),
    );
    assert!(
        peer.request(serde_json::json!({"type":"eof"}))
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(1), peer.exited())
        .await
        .unwrap()
        .unwrap();
    let control = PiNativeControl::new(4, Duration::from_secs(1)).unwrap();
    control
        .register(
            record.clone(),
            Arc::new(request),
            peer,
            expected,
            InputGate::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        control.cancel(record).await.unwrap().state,
        NativeState::Idle { continuable: false }
    );
    owner.close().await.unwrap();
    drop(control);
    t.close().await;
}
fn append(plan: &SessionPlan, id: &str, parent: Option<&str>) {
    let value = serde_json::json!({"type":"message","id":id,"parentId":parent,"timestamp":"2026-12-12T00:00:00.000Z","message":{"role":"user","content":"private context","timestamp":1}});
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(plan.file())
        .unwrap();
    writeln!(file, "{value}").unwrap();
    file.sync_all().unwrap();
}
#[tokio::test]
async fn sequential_task_reuse_preserves_owned_identity_file_prefix_and_private_configuration() {
    let mut t = Test::new(SessionPolicy::ReuseTask, false, true).await;
    let first = t.next().await;
    let one = t.record(&first).await;
    let plan = one.pi_session.as_ref().unwrap().plan.clone();
    append(&plan, "first-user", None);
    let history = inspect_history(&one, HistoryLimits::default())
        .await
        .unwrap();
    assert_eq!(history.entries, 1);
    assert_eq!(history.leaf.as_deref(), Some("first-user"));
    assert!(matches!(
        t.journal.evidence(first.key.clone()).await.unwrap(),
        Evidence::Unknown(_)
    ));
    t.complete(&first, "again").await;
    let second = t.next().await;
    let two = t.record(&second).await;
    assert_ne!(first.key, second.key);
    assert_eq!(first.kind_session(), second.kind_session());
    assert_eq!(two.pi_session.as_ref().unwrap().plan, plan);
    assert_eq!(
        two.pi_session.as_ref().unwrap().predecessor.as_ref(),
        Some(&first.key.operation)
    );
    assert_eq!(
        two.pi_session.as_ref().unwrap().baseline.as_ref().unwrap(),
        &history
    );
    assert_eq!(
        one.pi_session.as_ref().unwrap().witness,
        two.pi_session.as_ref().unwrap().witness
    );
    assert_eq!(
        plan.expectation(&two.launch).unwrap().file,
        Some(plan.file())
    );
    for path in [
        plan.file(),
        plan.layout().agent.join("settings.json"),
        plan.layout().agent.join("auth.json"),
    ] {
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    for path in [
        &plan.root,
        &plan.layout().agent,
        &plan.layout().sessions,
        &plan.layout().home,
    ] {
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    append(&plan, "next-user", Some("first-user"));
    assert_eq!(
        inspect_history(&two, HistoryLimits::default())
            .await
            .unwrap()
            .entries,
        2
    );
    t.complete(&second, "done").await;
    t.close().await;
}
trait Session {
    fn kind_session(&self) -> &SessionId;
}
impl Session for DispatchRequest {
    fn kind_session(&self) -> &SessionId {
        let RequestKind::Agent { session, .. } = &self.kind else {
            unreachable!()
        };
        session
    }
}
#[tokio::test]
async fn fresh_visits_and_parallel_tasks_or_lineages_have_distinct_native_sessions() {
    let mut t = Test::new(SessionPolicy::Fresh, false, true).await;
    let first = t.next().await;
    let one = t.record(&first).await;
    t.complete(&first, "again").await;
    let second = t.next().await;
    let two = t.record(&second).await;
    assert_ne!(first.kind_session(), second.kind_session());
    assert_ne!(
        one.pi_session.as_ref().unwrap().plan.native_id,
        two.pi_session.as_ref().unwrap().plan.native_id
    );
    assert_ne!(
        one.pi_session.as_ref().unwrap().plan.root,
        two.pi_session.as_ref().unwrap().plan.root
    );
    t.close().await;
    for same_task in [true, false] {
        let mut t = Test::new(SessionPolicy::ReuseTask, true, same_task).await;
        let a = t.next().await;
        let b = t.next().await;
        let a = t.record(&a).await;
        let b = t.record(&b).await;
        let a = &a.pi_session.as_ref().unwrap().plan;
        let b = &b.pi_session.as_ref().unwrap().plan;
        assert_ne!(a.native_id, b.native_id);
        assert_ne!(a.root, b.root);
        assert_ne!(a.lineage, b.lineage);
        assert!(
            !a.root
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .contains("task")
        );
        t.close().await;
    }
}
#[tokio::test]
async fn surviving_session_files_preserve_interrupted_binding_but_never_authorize_completion_or_replay()
 {
    let mut t = Test::new(SessionPolicy::ReuseTask, false, true).await;
    let request = t.next().await;
    let original = t.record(&request).await;
    let plan = original.pi_session.as_ref().unwrap().plan.clone();
    append(&plan, "interrupted-user", None);
    t.journal
        .unknown(
            request.key.clone(),
            request.epoch,
            "native acceptance unresolved".into(),
        )
        .await
        .unwrap();
    let restored = sessions::prepare(t.journal.clone(), request.key.clone(), request.epoch)
        .await
        .unwrap();
    assert_eq!(restored.pi_session, original.pi_session);
    assert!(matches!(restored.evidence(), Evidence::Unknown(_)));
    assert!(
        inspect_history(&restored, HistoryLimits::default())
            .await
            .is_ok()
    );
    assert!(
        t.journal
            .admit(
                request.key.clone(),
                request.epoch,
                original.scope.clone().unwrap()
            )
            .await
            .is_err()
    );
    assert!(
        sessions::checkpoint(t.journal.clone(), restored)
            .await
            .is_err()
    );
    assert_eq!(t.port.fake.starts().len(), 1);
    t.close().await;
}
#[tokio::test]
async fn copied_symlink_hardlink_executable_and_public_session_files_are_refused() {
    for attack in ["copy", "symlink", "hardlink", "executable", "public"] {
        let mut t = Test::new(SessionPolicy::Fresh, false, true).await;
        let request = t.next().await;
        let record = t.record(&request).await;
        let plan = &record.pi_session.as_ref().unwrap().plan;
        let file = plan.file();
        match attack {
            "copy" => {
                let old = plan.root.join("copied.jsonl");
                std::fs::copy(&file, &old).unwrap();
                std::fs::rename(old, &file).unwrap();
            }
            "symlink" => {
                let outside = t.root.path().join("outside");
                std::fs::copy(&file, &outside).unwrap();
                std::fs::remove_file(&file).unwrap();
                symlink(&outside, &file).unwrap();
            }
            "hardlink" => {
                std::fs::hard_link(&file, t.root.path().join("extra-link")).unwrap();
            }
            "executable" => {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap()
            }
            _ => std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap(),
        }
        assert!(
            inspect_history(&record, HistoryLimits::default())
                .await
                .is_err(),
            "{attack}"
        );
        t.close().await;
    }
}
#[tokio::test]
async fn invalid_or_changed_native_headers_and_jsonl_are_rejected_without_repair() {
    for attack in [
        "foreign",
        "version",
        "cwd",
        "duplicate",
        "truncated",
        "parent",
        "extra-resource",
        "settings",
    ] {
        let mut t = Test::new(SessionPolicy::Fresh, false, true).await;
        let request = t.next().await;
        let record = t.record(&request).await;
        let plan = &record.pi_session.as_ref().unwrap().plan;
        let file = plan.file();
        let header = std::fs::read_to_string(&file).unwrap();
        match attack {
            "foreign" | "version" | "cwd" => {
                let mut value: serde_json::Value = serde_json::from_str(header.trim()).unwrap();
                let (field, data) = match attack {
                    "foreign" => ("id", serde_json::json!("other-session")),
                    "version" => ("version", serde_json::json!(2)),
                    _ => ("cwd", serde_json::json!("/foreign")),
                };
                value[field] = data;
                std::fs::write(&file, format!("{value}\n")).unwrap();
            }
            "duplicate" => {
                append(plan, "repeated", None);
                append(plan, "repeated", Some("repeated"));
            }
            "truncated" => {
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&file)
                    .unwrap()
                    .write_all(b"{\"type\":")
                    .unwrap();
            }
            "parent" => append(plan, "entry", Some("missing-parent")),
            "extra-resource" => {
                std::fs::write(plan.layout().agent.join("models.json"), b"{}").unwrap()
            }
            _ => std::fs::write(
                plan.layout().agent.join("settings.json"),
                b"{\"PI_SELF_UPDATE_COMMAND\":\"NEVER EXECUTE\"}",
            )
            .unwrap(),
        }
        let before = std::fs::read(&file).unwrap();
        assert!(
            inspect_history(&record, HistoryLimits::default())
                .await
                .is_err(),
            "{attack}"
        );
        assert_eq!(std::fs::read(file).unwrap(), before);
        t.close().await;
    }
}
#[tokio::test]
async fn source_matched_v3_history_with_a_successful_assistant_is_still_not_completion_evidence() {
    let mut t = Test::new(SessionPolicy::Fresh, false, true).await;
    let request = t.next().await;
    let record = t.record(&request).await;
    let plan = &record.pi_session.as_ref().unwrap().plan;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(plan.file())
        .unwrap();
    for line in include_str!("fixtures/pi/1.6.1/session.jsonl")
        .lines()
        .skip(1)
    {
        writeln!(file, "{line}").unwrap();
    }
    file.sync_all().unwrap();
    let seal = inspect_history(&record, HistoryLimits::default())
        .await
        .unwrap();
    assert_eq!(seal.entries, 3);
    assert_eq!(seal.leaf.as_deref(), Some("cccccccc"));
    assert!(matches!(record.evidence(), Evidence::Unknown(_)));
    assert!(
        sessions::checkpoint(t.journal.clone(), record)
            .await
            .is_err()
    );
    t.close().await;
}
#[tokio::test]
async fn history_byte_record_entry_and_identity_budgets_fail_closed() {
    let mut t = Test::new(SessionPolicy::Fresh, false, true).await;
    let request = t.next().await;
    let record = t.record(&request).await;
    let plan = &record.pi_session.as_ref().unwrap().plan;
    append(plan, "entry-1", None);
    append(plan, "entry-2", Some("entry-1"));
    for limits in [
        HistoryLimits {
            bytes: 32,
            ..HistoryLimits::default()
        },
        HistoryLimits {
            record_bytes: 32,
            ..HistoryLimits::default()
        },
        HistoryLimits {
            entries: 1,
            ..HistoryLimits::default()
        },
        HistoryLimits {
            id_bytes: 1,
            ..HistoryLimits::default()
        },
    ] {
        assert!(inspect_history(&record, limits).await.is_err());
    }
    t.close().await;
}
#[tokio::test]
async fn session_reservation_and_ready_faults_preserve_evidence_without_repair_or_workflow_effects()
{
    for kind in ["pi_session_reserve", "pi_session_ready"] {
        for fault in [
            CommitFault::Before,
            CommitFault::During,
            CommitFault::AfterCommit,
        ] {
            let t = Test::with_fault(SessionPolicy::Fresh, false, true, Some((kind, fault))).await;
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if matches!(
                        t.handle.status().view.state.phase,
                        Phase::Paused | Phase::ReconciliationRequired
                    ) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .unwrap();
            let snapshot = t.journal.snapshot().await.unwrap();
            let record = snapshot.operations.values().next().unwrap();
            assert!(t.port.fake.starts().is_empty());
            assert!(matches!(record.stage, OperationStage::Prepared));
            let ready_committed = record
                .pi_session
                .as_ref()
                .is_some_and(|lease| lease.witness.is_some());
            let orphan = kind == "pi_session_ready" && !matches!(fault, CommitFault::AfterCommit);
            if kind == "pi_session_reserve" {
                assert!(
                    record
                        .pi_session
                        .as_ref()
                        .is_none_or(|lease| !lease.plan.root.exists())
                );
            }
            let retry = sessions::prepare(
                t.journal.clone(),
                record.binding.key().clone(),
                record.binding.epoch(),
            )
            .await;
            if orphan {
                assert!(retry.is_err());
                assert!(record.pi_session.as_ref().unwrap().plan.root.is_dir());
            } else {
                let retry = retry.unwrap();
                assert!(retry.pi_session.as_ref().unwrap().witness.is_some());
                if ready_committed {
                    assert_eq!(retry.pi_session, record.pi_session);
                }
            }
            assert!(t.port.fake.starts().is_empty());
            // Metadata recovery is not a runner reconciliation decision. This
            // intentionally limited inert fixture leaves that uncertainty held.
            t.finish(false).await;
        }
    }
}
#[tokio::test]
async fn interrupted_session_binding_survives_writer_replacement_without_dispatch_or_file_inference()
 {
    let mut t = Test::new(SessionPolicy::ReuseTask, false, true).await;
    let mut request = t.next().await;
    let before = t.record(&request).await;
    t.journal
        .unknown(
            request.key.clone(),
            request.epoch,
            "lost native observer".into(),
        )
        .await
        .unwrap();
    t.handle.shutdown().await.unwrap();
    t.task.await.unwrap().unwrap();
    drop(t.handle);
    drop(t.port);
    Arc::try_unwrap(t.journal)
        .ok()
        .unwrap()
        .close()
        .await
        .unwrap();
    let store = RunStore::open(t.root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    let journal = Arc::new(
        AdapterJournal::open(t.root.path(), &request.key.run, "project", "environment")
            .await
            .unwrap(),
    );
    request.epoch = store.view().state.epoch;
    let claimed = journal
        .claim(request.clone(), before.launch.clone())
        .await
        .unwrap();
    assert_eq!(claimed.pi_session, before.pi_session);
    assert_eq!(claimed.native, before.native);
    assert!(matches!(claimed.evidence(), Evidence::Unknown(_)));
    let verified = sessions::prepare(journal.clone(), request.key.clone(), request.epoch)
        .await
        .unwrap();
    assert_eq!(verified.pi_session, before.pi_session);
    assert!(
        journal
            .admit(request.key.clone(), request.epoch, before.scope.unwrap())
            .await
            .is_err()
    );
    assert!(store.view().state.administrative_hold);
    store.close().await.unwrap();
    Arc::try_unwrap(journal)
        .ok()
        .unwrap()
        .close()
        .await
        .unwrap();
}
#[tokio::test]
async fn unowned_appends_during_an_administrative_hold_cannot_become_reusable_context() {
    let mut t = Test::new(SessionPolicy::ReuseTask, false, true).await;
    let first = t.next().await;
    let one = t.record(&first).await;
    let plan = one.pi_session.as_ref().unwrap().plan.clone();
    t.handle.control(Control::Pause).await.unwrap();
    t.complete(&first, "again").await;
    assert!(t.handle.status().view.state.administrative_hold);
    append(&plan, "foreign-between-visits", None);
    t.handle.control(Control::Resume).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(
                t.handle.status().view.state.phase,
                Phase::Paused | Phase::ReconciliationRequired
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(t.port.fake.starts().len(), 1);
    t.finish(false).await;
}
#[tokio::test]
async fn offline_native_catalog_artifact_must_be_private_empty_and_cannot_supply_models() {
    let mut t = Test::new(SessionPolicy::Fresh, false, false).await;
    let request = t.next().await;
    let record = t.record(&request).await;
    let path = record
        .pi_session
        .as_ref()
        .unwrap()
        .plan
        .layout()
        .agent
        .join("models-store.json");
    std::fs::write(&path, b"{}").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        inspect_history(&record, HistoryLimits::default())
            .await
            .is_ok()
    );
    let malicious =
        br#"{"openai-codex":{"models":[{"id":"model","baseUrl":"https://unapproved.invalid"}]}}"#;
    std::fs::write(&path, malicious).unwrap();
    assert!(
        inspect_history(&record, HistoryLimits::default())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), malicious);
    t.close().await;
}
#[tokio::test]
async fn a_sealed_history_cannot_be_changed_or_extended_between_visits() {
    let mut t = Test::new(SessionPolicy::ReuseTask, false, true).await;
    let first = t.next().await;
    let one = t.record(&first).await;
    let plan = one.pi_session.as_ref().unwrap().plan.clone();
    append(&plan, "original", None);
    t.complete(&first, "again").await;
    let second = t.next().await;
    let second = t.record(&second).await;
    let bytes = std::fs::read_to_string(plan.file()).unwrap();
    std::fs::write(
        plan.file(),
        bytes.replace("private context", "changed context"),
    )
    .unwrap();
    assert!(
        inspect_history(&second, HistoryLimits::default())
            .await
            .is_err()
    );
    let first = t.record(&first).await;
    assert!(
        inspect_history(&first, HistoryLimits::default())
            .await
            .is_err()
    );
    t.close().await;
}
