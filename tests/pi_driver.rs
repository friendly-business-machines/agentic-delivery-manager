#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "support/child_scope.rs"]
mod child_scope;
#[allow(dead_code)]
#[path = "support/protocol_fixture.rs"]
mod protocol;
use agentic_delivery_manager::{
    adapters::{
        authority::*,
        contracts::*,
        environment::*,
        host::*,
        journal::*,
        pi::{driver::*, profile::*},
        preflight::*,
        preparation::*,
        profiles::*,
        scope::*,
        service::*,
        skills::*,
    },
    load_factory,
    model::*,
    run_store::RunStore,
    runner::{fakes::*, ports::*, records::*, *},
};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
struct Environment {
    mode: String,
    directory: String,
}
impl EnvironmentProvider for Environment {
    fn resolve(&self, _: String) -> PortFuture<'_, SecretEnvironment> {
        Box::pin(async {
            SecretEnvironment::new(
                [
                    ("ADM_FIXTURE_MODE".into(), self.mode.clone()),
                    ("ADM_FIXTURE_STATE_DIR".into(), self.directory.clone()),
                ]
                .into(),
            )
        })
    }
}
struct Test {
    root: tempfile::TempDir,
    journal: Arc<AdapterJournal>,
    driver: PiDriver,
    scope: Arc<child_scope::ChildScope>,
    port: ServicePort,
    prepared: Arc<PreparedWorkflow>,
    owner: ServiceOwner,
    handle: Handle,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}
impl Test {
    async fn new(visits: usize) -> Self {
        Self::with_mode(visits, "driver-auto").await
    }
    async fn with_mode(visits: usize, mode: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        let cwd = DirectoryWitness::capture(&cwd).unwrap();
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        let nodes = (0..visits)
            .map(|index| Node::Agent {
                id: format!("work{index}"),
                agent: "coordinator".into(),
                outcomes: vec!["done".into()],
                context: Context::Task,
                session: SessionPolicy::ReuseTask,
            })
            .chain(std::iter::once(Node::Terminal {
                id: "done".into(),
                label: "Done".into(),
                result: TerminalResult::Succeeded,
            }))
            .collect();
        let graph = Workflow {
            id: "live-pi".into(),
            entry: "work0".into(),
            nodes,
            routes: (0..visits)
                .map(|index| Route {
                    source: format!("work{index}"),
                    outcome: "done".into(),
                    target: if index + 1 == visits {
                        "done".into()
                    } else {
                        format!("work{}", index + 1)
                    },
                    max_traversals: None,
                    limit_scope: None,
                    on_limit: None,
                })
                .collect(),
            max_runtime_seconds: None,
            count_human_wait: false,
            on_runtime_limit: None,
            triggers: vec![],
            backlog: None,
        };
        factory.workflows.clear();
        factory.workflows.insert(
            "live-pi".into(),
            SourcedWorkflow {
                source: "fixture".into(),
                graph,
            },
        );
        let header = Arc::new(
            FrozenRun::new(
                factory,
                "live-pi",
                RunId::new("live-pi").unwrap(),
                ProposalId::new("proposal").unwrap(),
                "project",
                "environment",
            )
            .unwrap(),
        );
        let store = RunStore::create(root.path(), (*header).clone())
            .await
            .unwrap();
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
        let scope = Arc::new(child_scope::ChildScope::new(
            root.path().join("scope-state"),
        ));
        let executable =
            capture_executable(protocol::binary(), NATIVE_VERSION, 128 * 1024 * 1024).unwrap();
        let model = ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        };
        let policy = AuthorityProfile {
            version: 1,
            name: "fixture-only-no-model".into(),
            executables: [(executable.path.clone(), executable.content.clone())].into(),
            directories: [(cwd.binding().path.clone(), cwd.binding().identity.clone())].into(),
            tools: Default::default(),
            models: [model.clone()].into(),
            anonymous_models: [model.clone()].into(),
            command_execution: false,
            credential_references: Default::default(),
            environment_reference: "fixture-environment".into(),
            environment_keys: ["ADM_FIXTURE_MODE".into(), "ADM_FIXTURE_STATE_DIR".into()].into(),
            credential_keys: Default::default(),
            scope_profile: "fixture-pidfd-no-forks".into(),
        };
        let launch = LaunchBinding {
            version: 1,
            project: "project".into(),
            environment: "environment".into(),
            factory_fingerprint: Sha256Digest::try_from(header.fingerprint.clone()).unwrap(),
            directory: cwd.binding().clone(),
            adapter: "pi".into(),
            profile: PROFILE_NAME.into(),
            executable: executable.clone(),
            model: Some(model),
            tools: Default::default(),
            authority: policy.reference().unwrap(),
            scope_profile: policy.scope_profile.clone(),
            credential_reference: None,
            environment_reference: policy.environment_reference.clone(),
        };
        let environments = Arc::new(
            EnvironmentPreparation::new(
                vec![policy],
                Arc::new(Environment {
                    mode: mode.into(),
                    directory: scope.root.to_str().unwrap().into(),
                }),
                None,
                EnvironmentLimits::default(),
            )
            .unwrap(),
        );
        let resources =
            materialize_workflow(store.directory(), &header, MaterializationLimits::default())
                .await
                .unwrap();
        let verifier = Arc::new(
            ConfiguredPreparation::new(
                header.clone(),
                resources,
                environments,
                Arc::new(
                    LocalIdentityVerifier::new(vec![cwd], vec![executable], 128 * 1024 * 1024)
                        .unwrap(),
                ),
            )
            .await
            .unwrap(),
        );
        let driver = PiDriver::new(
            journal.clone(),
            scope.clone(),
            verifier.clone(),
            "linux".into(),
            PiOptions {
                operations: 1,
                setup: Duration::from_secs(2),
                poll: Duration::from_millis(5),
                ..PiOptions::default()
            },
        )
        .unwrap();
        let mut registry = AdapterRegistry::default();
        registry
            .register(
                PiRpcProfile::baseline().adapter_profile().unwrap(),
                Arc::new(driver.clone()),
            )
            .unwrap();
        let launches = (0..visits)
            .map(|index| (format!("work{index}"), launch.clone()))
            .collect::<BTreeMap<_, _>>();
        let prepared = prepare_live(
            &store,
            journal.clone(),
            Arc::new(registry),
            Some(scope.clone()),
            verifier,
            LiveConfiguration {
                host: "linux".into(),
                launches,
                preparation_deadline: Duration::from_secs(2),
                max_records: 1000,
            },
        )
        .await
        .unwrap();
        assert!(
            scope.launches.lock().unwrap().is_empty(),
            "construction/preflight must never prompt"
        );
        let prepared = Arc::new(prepared);
        let (port, owner) = ServicePort::spawn(
            prepared.clone(),
            ServiceOptions {
                max_operations: 1,
                ..ServiceOptions::default()
            },
        )
        .unwrap();
        let contexts = FakeContexts::default();
        for index in 0..visits {
            contexts.bind(
                &format!("work{index}"),
                vec![],
                Some(TaskId::new("same-task").unwrap()),
            );
        }
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(port.clone()),
            Arc::new(contexts),
            Arc::new(ManualClock::default()),
            Options {
                max_in_flight: 1,
                ..Options::default()
            },
        )
        .unwrap();
        Self {
            root,
            journal,
            driver,
            scope,
            port,
            prepared,
            owner,
            handle,
            task: Some(task),
        }
    }
    async fn completed(&mut self) {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let status = self.handle.status();
                assert!(status.problem.is_none(), "{:?}", status.problem);
                if status.ready && matches!(status.view.state.phase, Phase::Completed { .. }) {
                    break;
                }
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
    }
    async fn replace_paused_writer(&mut self) {
        self.handle.shutdown().await.unwrap();
        self.task.take().unwrap().await.unwrap().unwrap();
        let store = RunStore::open(
            self.root.path(),
            &RunId::new("live-pi").unwrap(),
            "project",
            "environment",
        )
        .await
        .unwrap();
        self.prepared.rebind_writer(&store).await.unwrap();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(self.port.clone()),
            Arc::new(FakeContexts::default()),
            Arc::new(ManualClock::default()),
            Options {
                max_in_flight: 1,
                ..Options::default()
            },
        )
        .unwrap();
        self.handle = handle;
        self.task = Some(task);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let status = self.handle.status();
                assert!(status.problem.is_none(), "{:?}", status.problem);
                if status.ready && matches!(status.view.state.phase, Phase::Paused) {
                    break;
                }
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
    }
    async fn close(mut self) {
        let stopped = self.handle.shutdown().await;
        let task = self.task.take().unwrap().await.unwrap();
        let backend = self.owner.close().await.unwrap();
        let native = self.driver.close().await.unwrap();
        assert!(stopped.is_ok(), "{stopped:?}");
        assert!(task.is_ok(), "{task:?}");
        assert!(backend.uncertain.is_empty(), "{backend:?}");
        assert!(native.is_empty(), "{native:?}");
        drop(self.handle);
        drop(self.port);
        drop(self.prepared);
        drop(self.driver);
        Arc::try_unwrap(self.journal)
            .ok()
            .expect("live Pi journal leaked")
            .close()
            .await
            .unwrap();
        drop(self.root);
    }
}
#[tokio::test]
async fn concrete_pi_driver_prepares_prompts_commits_and_acknowledges_without_an_installed_harness()
{
    let mut t = Test::new(1).await;
    t.completed().await;
    assert_eq!(t.scope.launches.lock().unwrap().len(), 1);
    let snapshot = t.journal.snapshot().await.unwrap();
    assert_eq!(snapshot.operations.len(), 1);
    let record = snapshot.operations.values().next().unwrap();
    assert!(matches!(
        record.stage,
        agentic_delivery_manager::adapters::ledger::OperationStage::Completed { .. }
    ));
    assert!(record.current_input().unwrap().observed);
    t.close().await;
}
#[tokio::test]
async fn explicit_resume_keeps_the_visit_and_old_stop_cannot_target_the_new_child() {
    use agentic_delivery_manager::adapters::{inputs::InputState, ledger::OperationStage};
    let mut t = Test::with_mode(1, "driver-pause").await;
    let original = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = t.journal.snapshot().await.unwrap();
            if let Some(record) = snapshot.operations.values().find(|record| {
                record.current_input().is_some_and(|input| {
                    input.observed && matches!(input.state, InputState::Accepted { .. })
                })
            }) {
                break record.clone();
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    let paused = t.handle.control(Control::Pause).await.unwrap();
    assert!(matches!(paused.state.phase, Phase::Paused));
    let stopped =
        t.journal.snapshot().await.unwrap().operations[&original.binding.key().operation].clone();
    assert_eq!(
        stopped.stage,
        OperationStage::Quiescent { continuable: true }
    );
    let old = t.driver.suspend(ExecutionControl {
        key: original.binding.key().clone(),
        epoch: original.binding.epoch(),
    });
    t.replace_paused_writer().await;
    assert_eq!(
        t.scope.launches.lock().unwrap().len(),
        1,
        "replacement/reconciliation must not resume Pi"
    );
    t.handle.control(Control::Resume).await.unwrap();
    let continued = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let record = t.journal.snapshot().await.unwrap().operations
                [&original.binding.key().operation]
                .clone();
            if record.continuations.len() == 1
                && record
                    .current_input()
                    .is_some_and(|input| matches!(input.state, InputState::Accepted { .. }))
            {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    assert!(continued.binding.same_payload(&original.binding));
    assert_eq!(continued.binding.epoch(), 2);
    assert_eq!(continued.initial_input, original.initial_input);
    assert_ne!(continued.scope, original.scope);
    assert!(old.await.is_err());
    std::fs::write(t.scope.root.join("release"), b"finish continuation").unwrap();
    t.completed().await;
    assert_eq!(t.scope.launches.lock().unwrap().len(), 2);
    assert_eq!(t.journal.snapshot().await.unwrap().operations.len(), 1);
    t.close().await;
}
#[tokio::test]
async fn sequential_reuse_is_private_and_releases_the_single_native_process_slot() {
    let mut t = Test::new(3).await;
    t.completed().await;
    let snapshot = t.journal.snapshot().await.unwrap();
    assert_eq!(t.scope.launches.lock().unwrap().len(), 3);
    assert_eq!(
        snapshot
            .operations
            .values()
            .map(|record| record.pi_session.as_ref().unwrap().plan.native_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        1
    );
    assert_eq!(
        snapshot
            .operations
            .values()
            .filter(|record| record.pi_session.as_ref().unwrap().predecessor.is_some())
            .count(),
        2
    );
    t.close().await;
}
