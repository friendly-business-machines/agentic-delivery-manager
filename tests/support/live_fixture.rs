//! Explicit credential-free integrated embedding, using reviewed fixture children.
#[path = "child_scope.rs"]
pub mod child_scope;
#[allow(dead_code)]
#[path = "protocol_fixture.rs"]
pub mod protocol;
use agentic_delivery_manager::{
    adapters::{
        authority::*,
        command::{self, CommandDriver, CommandOptions},
        contracts::*,
        environment::*,
        host::*,
        journal::*,
        pi::{driver::*, profile::PiRpcProfile},
        preflight::*,
        preparation::*,
        profiles::*,
        scope::*,
        service::*,
        skills::*,
    },
    load_factory,
    model::*,
    run_store::{CloseObserver, FailureInjector, RunStore},
    runner::{fakes::*, ports::*, records::*, *},
};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
struct Environment {
    values: BTreeMap<String, String>,
    scope: Arc<child_scope::ChildScope>,
}
impl EnvironmentProvider for Environment {
    fn resolve(&self, _: String) -> PortFuture<'_, SecretEnvironment> {
        Box::pin(async {
            let mut values = self.values.clone();
            values.insert(
                "ADM_FIXTURE_MODE".into(),
                self.scope.mode.lock().unwrap().clone(),
            );
            SecretEnvironment::new(values)
        })
    }
}
pub struct Live {
    pub root: tempfile::TempDir,
    pub cwd: std::path::PathBuf,
    pub header: Arc<FrozenRun>,
    pub journal: Arc<AdapterJournal>,
    pub pi: PiDriver,
    pub command: CommandDriver,
    pub scope: Arc<child_scope::ChildScope>,
    pub prepared: Arc<PreparedWorkflow>,
    pub port: ServicePort,
    pub owner: Option<ServiceOwner>,
    pub handle: Handle,
    pub task: Option<tokio::task::JoinHandle<Result<()>>>,
    pub clock: ManualClock,
    pub contexts: FakeContexts,
    pub closed: CloseObserver,
    pub options: Options,
    pub faults: FailureInjector,
}
impl Live {
    pub async fn new(build: impl FnOnce(&Path, &Path) -> (Workflow, FakeContexts)) -> Self {
        Self::with_options(build, Options::default(), 1024 * 1024).await
    }
    pub async fn with_options(
        build: impl FnOnce(&Path, &Path) -> (Workflow, FakeContexts),
        options: Options,
        output_bytes: usize,
    ) -> Self {
        Self::with_hook(build, options, output_bytes, |_| {}).await
    }
    pub async fn with_hook(
        build: impl FnOnce(&Path, &Path) -> (Workflow, FakeContexts),
        options: Options,
        output_bytes: usize,
        hook: impl FnOnce(&Arc<child_scope::ChildScope>),
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        let directory = DirectoryWitness::capture(&cwd).unwrap();
        let binary = protocol::binary();
        let (graph, contexts) = build(&cwd, binary);
        let workflow = graph.id.clone();
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        factory.workflows.clear();
        factory.workflows.insert(
            workflow.clone(),
            SourcedWorkflow {
                source: "credential-free live fixture".into(),
                graph,
            },
        );
        let header = Arc::new(
            FrozenRun::new(
                factory,
                &workflow,
                RunId::new("live-fixture").unwrap(),
                ProposalId::new("proposal").unwrap(),
                "project",
                "environment",
            )
            .unwrap(),
        );
        let store = RunStore::create(root.path(), (*header).clone())
            .await
            .unwrap();
        let closed = store.closed();
        let faults = store.failure_injector();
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
        hook(&scope);
        let oauth = scope.oauth_low.load(std::sync::atomic::Ordering::SeqCst);
        let model = ModelBinding {
            provider: if oauth { "openai-codex" } else { "provider" }.into(),
            model: "model".into(),
        };
        let mut executables = BTreeMap::new();
        let mut node_executables = BTreeMap::new();
        for node in &header.graph().nodes {
            let (path, version) = match node {
                Node::Agent { .. } => (binary.to_owned(), "1.6.1"),
                Node::Command { argv, .. } => {
                    let path = Path::new(&argv[0]);
                    (
                        if path.is_absolute() {
                            path.to_owned()
                        } else if path.components().count() > 1 {
                            cwd.join(path)
                        } else {
                            binary.to_owned()
                        },
                        "operator-reviewed-fixture",
                    )
                }
                _ => continue,
            };
            let version = if path == binary { "1.6.1" } else { version };
            let executable = capture_executable(&path, version, 128 * 1024 * 1024).unwrap();
            executables.insert(executable.path.clone(), executable.content.clone());
            node_executables.insert(node.id().to_owned(), executable);
        }
        let values = [
            (
                "PATH".into(),
                binary.parent().unwrap().to_str().unwrap().into(),
            ),
            (
                "ADM_LITERAL_VALUE".into(),
                "explicit value ; $not-expanded".into(),
            ),
            ("ADM_FIXTURE_MODE".into(), "driver-auto".into()),
            (
                "ADM_FIXTURE_STATE_DIR".into(),
                scope.root.to_str().unwrap().into(),
            ),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();
        let policy = AuthorityProfile {
            version: 1,
            name: "credential-free reviewed fixture authority".into(),
            executables,
            directories: [(
                directory.binding().path.clone(),
                directory.binding().identity.clone(),
            )]
            .into(),
            tools: Default::default(),
            models: [model.clone()].into(),
            anonymous_models: if oauth {
                Default::default()
            } else {
                [model.clone()].into()
            },
            command_execution: true,
            credential_references: if oauth {
                [("subscription-fixture".into(), "openai-codex".into())].into()
            } else {
                Default::default()
            },
            environment_reference: "fixture".into(),
            environment_keys: values.keys().cloned().collect(),
            credential_keys: if oauth {
                [agentic_delivery_manager::adapters::pi::oauth::CARRIER.into()].into()
            } else {
                Default::default()
            },
            scope_profile: "fixture-pidfd-no-forks".into(),
        };
        let mut launches = BTreeMap::new();
        for node in &header.graph().nodes {
            if let Some(executable) = node_executables.get(node.id()) {
                let pi = matches!(node, Node::Agent { .. });
                launches.insert(
                    node.id().into(),
                    LaunchBinding {
                        version: 1,
                        project: "project".into(),
                        environment: "environment".into(),
                        factory_fingerprint: Sha256Digest::try_from(header.fingerprint.clone())
                            .unwrap(),
                        directory: directory.binding().clone(),
                        adapter: if pi { "pi" } else { "command" }.into(),
                        profile: if pi {
                            if oauth {
                                agentic_delivery_manager::adapters::pi::profile::OAUTH_LOW_PROFILE
                            } else {
                                agentic_delivery_manager::adapters::pi::profile::PROFILE_NAME
                            }
                        } else {
                            command::PROFILE_NAME
                        }
                        .into(),
                        executable: executable.clone(),
                        model: if pi { Some(model.clone()) } else { None },
                        tools: Default::default(),
                        authority: policy.reference().unwrap(),
                        scope_profile: policy.scope_profile.clone(),
                        credential_reference: if pi && oauth {
                            Some("subscription-fixture".into())
                        } else {
                            None
                        },
                        environment_reference: policy.environment_reference.clone(),
                    },
                );
            }
        }
        let resources =
            materialize_workflow(store.directory(), &header, MaterializationLimits::default())
                .await
                .unwrap();
        let environments = Arc::new(
            EnvironmentPreparation::new(
                vec![policy],
                Arc::new(Environment {
                    values,
                    scope: scope.clone(),
                }),
                if oauth {
                    Some(Arc::new(
                        agentic_delivery_manager::adapters::pi::oauth::FileAccessProvider::new(
                            "subscription-fixture".into(),
                            scope.root.join("source-auth.json"),
                        )
                        .unwrap(),
                    ))
                } else {
                    None
                },
                EnvironmentLimits::default(),
            )
            .unwrap(),
        );
        let verifier = Arc::new(
            ConfiguredPreparation::new(
                header.clone(),
                resources,
                environments,
                Arc::new(
                    LocalIdentityVerifier::new(
                        vec![directory],
                        node_executables
                            .into_values()
                            .map(|executable| (executable.path.clone(), executable))
                            .collect::<BTreeMap<_, _>>()
                            .into_values()
                            .collect(),
                        128 * 1024 * 1024,
                    )
                    .unwrap(),
                ),
            )
            .await
            .unwrap(),
        );
        let pi = PiDriver::new(
            journal.clone(),
            scope.clone(),
            verifier.clone(),
            "linux".into(),
            PiOptions {
                operations: options.max_in_flight,
                setup: Duration::from_secs(2),
                poll: Duration::from_millis(5),
                ..PiOptions::default()
            },
        )
        .unwrap();
        let command = CommandDriver::new(
            journal.clone(),
            scope.clone(),
            verifier.clone(),
            "linux".into(),
            CommandOptions {
                operations: options.max_in_flight,
                output_bytes,
                deadline: Duration::from_secs(2),
                poll: Duration::from_millis(5),
                ..CommandOptions::default()
            },
        )
        .unwrap();
        let mut registry = AdapterRegistry::default();
        registry
            .register(
                if oauth {
                    PiRpcProfile::oauth_low()
                } else {
                    PiRpcProfile::baseline()
                }
                .adapter_profile()
                .unwrap(),
                Arc::new(pi.clone()),
            )
            .unwrap();
        registry
            .register(command::profile(), Arc::new(command.clone()))
            .unwrap();
        let prepared = Arc::new(
            prepare_live(
                &store,
                journal.clone(),
                Arc::new(registry),
                Some(scope.clone()),
                verifier,
                LiveConfiguration {
                    host: "linux".into(),
                    launches,
                    preparation_deadline: Duration::from_secs(3),
                    max_records: 10000,
                },
            )
            .await
            .unwrap(),
        );
        assert!(scope.launches.lock().unwrap().is_empty());
        let (port, owner) = ServicePort::spawn(
            prepared.clone(),
            ServiceOptions {
                max_operations: options.max_in_flight,
                ..ServiceOptions::default()
            },
        )
        .unwrap();
        let clock = ManualClock::default();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(port.clone()),
            Arc::new(contexts.clone()),
            Arc::new(clock.clone()),
            options.clone(),
        )
        .unwrap();
        Self {
            root,
            cwd,
            header,
            journal,
            pi,
            command,
            scope,
            prepared,
            port,
            owner: Some(owner),
            handle,
            task: Some(task),
            clock,
            contexts,
            closed,
            options,
            faults,
        }
    }
    pub async fn wait(&mut self, predicate: impl Fn(&Status) -> bool) -> Status {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let status = self.handle.status();
                if predicate(&status) {
                    break status;
                }
                assert!(status.problem.is_none(), "{:?}", status.problem);
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .expect("live fixture status deadline")
    }
    pub async fn completed(&mut self) -> Status {
        self.wait(|status| {
            status.ready && matches!(status.view.state.phase, Phase::Completed { .. })
        })
        .await
    }
    pub async fn restart(&mut self, crash: bool) {
        self.restart_gap(crash, Duration::ZERO).await
    }
    pub async fn restart_gap(&mut self, crash: bool, gap: Duration) {
        let task = self.task.take().unwrap();
        if crash {
            task.abort();
            let _ = task.await;
        } else {
            self.handle.shutdown().await.unwrap();
            task.await.unwrap().unwrap();
        }
        self.closed.clone().wait().await.unwrap();
        self.clock.advance(gap).unwrap();
        let store = RunStore::open(self.root.path(), &self.header.run, "project", "environment")
            .await
            .unwrap();
        self.closed = store.closed();
        self.faults = store.failure_injector();
        self.prepared.rebind_writer(&store).await.unwrap();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(self.port.clone()),
            Arc::new(self.contexts.clone()),
            Arc::new(self.clock.clone()),
            self.options.clone(),
        )
        .unwrap();
        self.handle = handle;
        self.task = Some(task);
    }
    pub async fn close(mut self, clean: bool) {
        let runner = self.handle.shutdown().await;
        let task = self.task.take().unwrap().await.unwrap();
        let backend = self.owner.take().unwrap().close().await.unwrap();
        let pi = self.pi.close().await.unwrap();
        let command = self.command.close().await.unwrap();
        self.closed.wait().await.unwrap();
        assert_eq!(runner.is_ok(), clean, "{runner:?}");
        assert_eq!(task.is_ok(), clean, "{task:?}");
        if clean {
            assert!(backend.uncertain.is_empty(), "{backend:?}");
            assert!(pi.is_empty(), "{pi:?}");
            assert!(command.is_empty(), "{command:?}");
        }
        drop(self.handle);
        drop(self.port);
        drop(self.prepared);
        drop(self.pi);
        drop(self.command);
        Arc::try_unwrap(self.journal)
            .ok()
            .expect("integrated native journal owner leaked")
            .close()
            .await
            .unwrap();
    }
}
