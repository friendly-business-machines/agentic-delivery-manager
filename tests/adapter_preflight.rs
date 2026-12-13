#[path = "support/receipt_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{contracts::*, journal::*, preflight::*, profiles::*, scope::*},
    load_factory,
    model::*,
    run_store::RunStore,
    runner::{ports::*, records::*},
};
use fixture::Fixture;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};
#[derive(Default)]
struct Spy {
    controls: AtomicUsize,
    invocations: AtomicUsize,
}
impl LiveDriver for Spy {
    fn bind_prepared(
        &self,
        _: agentic_delivery_manager::adapters::ledger::OperationRecord,
    ) -> Result<()> {
        Ok(())
    }
}
impl ExecutionPort for Spy {
    fn start(
        &self,
        _request: DispatchRequest,
        _events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async {
            self.invocations.fetch_add(1, Ordering::SeqCst);
            Ok(Evidence::Running)
        })
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.start(request, events)
    }
    fn inspect(&self, _control: ExecutionControl) -> ControlFuture {
        self.controls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Evidence::NeverStarted) })
    }
    fn suspend(&self, _control: ExecutionControl) -> ControlFuture {
        self.controls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Evidence::NeverStarted) })
    }
}
struct Scope {
    weak: AtomicBool,
}
impl ExecutionScope for Scope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            version: 1,
            name: "scope".into(),
            hosts: ["fixture-host".into()].into(),
            stable_identity: true,
            admission_fence: true,
            managed_descendants: true,
            quiescence_evidence: true,
            independent_stop: !self.weak.load(Ordering::SeqCst),
        }
    }
    fn prepare(
        &self,
        _binding: OperationBinding,
        _launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        Box::pin(async { panic!("preflight must not prepare operation work") })
    }
    fn spawn(&self, _scope: ScopeReference, _spec: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async { panic!("preflight must not launch workflow work") })
    }
    fn inspect(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async { panic!("metadata check is not native inspection") })
    }
    fn close_admission(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async { panic!("unused scope callback") })
    }
    fn stop(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async { panic!("unused scope callback") })
    }
}
struct Verifier {
    actual: Mutex<BTreeMap<String, LaunchBinding>>,
    calls: AtomicUsize,
    gate: watch::Sender<bool>,
}
impl PreparationVerifier for Verifier {
    fn verify(
        &self,
        header: Arc<FrozenRun>,
        node: Node,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut gate = self.gate.subscribe();
            gate.wait_for(|open| *open)
                .await
                .map_err(|e| e.to_string())?;
            assert_eq!(launch.factory_fingerprint.as_str(), header.fingerprint);
            if self.actual.lock().unwrap().get(node.id()) != Some(&launch) {
                return Err("changed host prerequisite".into());
            }
            Ok(())
        })
    }
}
fn profile(launch: &LaunchBinding) -> AdapterProfile {
    AdapterProfile {
        version: 1,
        harness: launch.adapter.clone(),
        name: launch.profile.clone(),
        executable_version: launch.executable.version.clone(),
        protocol: if launch.adapter == "command" {
            Protocol::NativeJson
        } else {
            Protocol::PiRpc
        },
        hosts: ["fixture-host".into()].into(),
        capabilities: Capabilities {
            explicit_sessions: launch.adapter != "command",
            exact_skills: launch.adapter != "command",
            attributed_outcomes: launch.adapter != "command",
            inspection: true,
            cancellation: true,
            scoped_quiescence: true,
            task_reuse: true,
        },
    }
}
fn configuration(launches: BTreeMap<String, LaunchBinding>) -> LiveConfiguration {
    LiveConfiguration {
        host: "fixture-host".into(),
        launches,
        preparation_deadline: Duration::from_secs(2),
        max_records: 100,
    }
}
fn dependencies(
    config: &LiveConfiguration,
) -> (Arc<AdapterRegistry>, Arc<Scope>, Arc<Verifier>, Arc<Spy>) {
    let spy = Arc::new(Spy::default());
    let mut registry = AdapterRegistry::default();
    for launch in config.launches.values() {
        if ["pi", "command"].contains(&launch.adapter.as_str())
            && registry.driver(&launch.adapter).is_err()
        {
            registry.register(profile(launch), spy.clone()).unwrap();
        }
    }
    (
        Arc::new(registry),
        Arc::new(Scope {
            weak: AtomicBool::new(false),
        }),
        Arc::new(Verifier {
            actual: Mutex::new(config.launches.clone()),
            calls: AtomicUsize::new(0),
            gate: watch::channel(true).0,
        }),
        spy,
    )
}
async fn simple(f: &Fixture) -> (PreparedWorkflow, Arc<Verifier>, Arc<Spy>) {
    let config = configuration([(f.request.node.clone(), f.launch.clone())].into());
    let (registry, scope, verifier, spy) = dependencies(&config);
    let prepared = prepare_live(
        f.store.as_ref().unwrap(),
        f.journal.clone(),
        registry,
        Some(scope),
        verifier.clone(),
        config,
    )
    .await
    .unwrap();
    (prepared, verifier, spy)
}
#[tokio::test]
async fn unsupported_later_fork_branch_limit_or_runtime_handler_blocks_every_workflow_dispatch() {
    for location in ["branch", "limit", "runtime"] {
        let base = Fixture::new().await;
        let mut factory = load_factory(std::path::Path::new("examples/proposal-factory")).unwrap();
        if location == "branch" {
            factory.agents.get_mut("reviewer").unwrap().harness = "claude-code".into();
        } else {
            let mut agent = factory.agents["coordinator"].clone();
            agent.id = "unsupported-handler".into();
            agent.harness = "claude-code".into();
            factory.agents.insert(agent.id.clone(), agent);
            let graph = &mut factory
                .workflows
                .get_mut("proposal-delivery")
                .unwrap()
                .graph;
            if location == "limit" {
                let node = graph
                    .nodes
                    .iter_mut()
                    .find(|n| n.id() == "rework_limit")
                    .unwrap();
                *node = Node::Agent {
                    id: "rework_limit".into(),
                    agent: "unsupported-handler".into(),
                    outcomes: vec!["rework".into(), "stop".into()],
                    context: Context::Task,
                    session: SessionPolicy::Fresh,
                };
            } else {
                graph.nodes.push(Node::Agent {
                    id: "runtime-handler".into(),
                    agent: "unsupported-handler".into(),
                    outcomes: vec!["done".into()],
                    context: Context::Proposal,
                    session: SessionPolicy::Fresh,
                });
                graph.routes.push(Route {
                    source: "runtime-handler".into(),
                    outcome: "done".into(),
                    target: "blocked".into(),
                    max_traversals: None,
                    limit_scope: None,
                    on_limit: None,
                });
                graph.on_runtime_limit = Some("runtime-handler".into());
            }
        }
        let header = FrozenRun::new(
            factory,
            "proposal-delivery",
            RunId::new("preflight-run").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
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
        let mut launches = BTreeMap::new();
        for node in &header.graph().nodes {
            let harness = match node {
                Node::Agent { agent, .. } => &header.factory.agents[agent].harness,
                Node::Command { .. } => "command",
                _ => continue,
            };
            let mut launch = base.launch.clone();
            launch.factory_fingerprint = header.fingerprint.clone().try_into().unwrap();
            launch.adapter = harness.into();
            if harness == "command" {
                launch.model = None;
            }
            launches.insert(node.id().into(), launch);
        }
        let config = configuration(launches);
        let (registry, scope, verifier, spy) = dependencies(&config);
        let error = match prepare_live(
            &store,
            journal.clone(),
            registry,
            Some(scope),
            verifier.clone(),
            config,
        )
        .await
        {
            Ok(_) => panic!("unimplemented handler must fail preflight"),
            Err(error) => error,
        };
        assert!(error.contains("claude-code"), "{location}: {error}");
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
        assert!(journal.snapshot().await.unwrap().operations.is_empty());
        store.close().await.unwrap();
        Arc::try_unwrap(journal)
            .ok()
            .unwrap()
            .close()
            .await
            .unwrap();
        base.close().await;
    }
}
#[tokio::test]
async fn incompatible_versions_capabilities_missing_launches_and_weak_scopes_fail_before_callbacks()
{
    let f = Fixture::new().await;
    for mode in ["version", "capability", "missing", "scope"] {
        let mut config = configuration([(f.request.node.clone(), f.launch.clone())].into());
        let (_, scope, verifier, spy) = dependencies(&config);
        let mut registered = profile(&f.launch);
        if mode == "version" {
            registered.executable_version = "unsupported".into();
        }
        if mode == "capability" {
            registered.capabilities.exact_skills = false;
        }
        if mode == "missing" {
            config.launches.clear();
        }
        if mode == "scope" {
            scope.weak.store(true, Ordering::SeqCst);
        }
        let mut registry = AdapterRegistry::default();
        registry.register(registered, spy.clone()).unwrap();
        assert!(
            prepare_live(
                f.store.as_ref().unwrap(),
                f.journal.clone(),
                Arc::new(registry),
                Some(scope),
                verifier.clone(),
                config
            )
            .await
            .is_err()
        );
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    }
    f.close().await;
}
#[tokio::test]
async fn actual_executable_cwd_authority_or_protocol_changes_block_admission_after_successful_preflight()
 {
    for mode in ["executable", "cwd", "authority", "protocol"] {
        let f = Fixture::new().await;
        let (prepared, verifier, spy) = simple(&f).await;
        {
            let mut actual = verifier.actual.lock().unwrap();
            let launch = actual.get_mut(&f.request.node).unwrap();
            match mode {
                "executable" => launch.executable.content = Sha256Digest::bytes(b"replaced binary"),
                "cwd" => launch.directory.identity = "replacement-directory".into(),
                "authority" => launch.authority = "broader-policy".into(),
                _ => launch.profile = "another-protocol".into(),
            }
        }
        let (events, _receiver) = mpsc::channel(1);
        assert!(
            prepared
                .reattach(f.request.clone(), events)
                .await
                .unwrap_err()
                .contains("prerequisites")
        );
        assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 2);
        drop(prepared);
        f.close().await;
    }
}
#[tokio::test]
async fn frozen_request_changes_and_stale_epochs_cannot_reach_a_driver() {
    let f = Fixture::new().await;
    let (prepared, _verifier, spy) = simple(&f).await;
    for mode in ["instructions", "outcomes", "context", "epoch", "argv"] {
        let mut request = f.request.clone();
        match mode {
            "instructions" => {
                let RequestKind::Agent { instructions, .. } = &mut request.kind else {
                    unreachable!()
                };
                instructions.push_str(" changed");
            }
            "outcomes" => {
                let RequestKind::Agent { outcomes, .. } = &mut request.kind else {
                    unreachable!()
                };
                outcomes.push("invented".into());
            }
            "context" => request.context.proposal = ProposalId::new("another").unwrap(),
            "epoch" => request.epoch = 2,
            _ => {
                request.kind = RequestKind::Command {
                    argv: vec!["NEVER_LAUNCH".into()],
                }
            }
        }
        let (events, _receiver) = mpsc::channel(1);
        assert!(prepared.reattach(request, events).await.is_err());
    }
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    drop(prepared);
    f.close().await;
}
#[tokio::test]
async fn stopping_a_deferred_revalidation_fences_the_old_future_before_driver_invocation() {
    let f = Fixture::new().await;
    let (prepared, verifier, spy) = simple(&f).await;
    let prepared = Arc::new(prepared);
    verifier.gate.send_replace(false);
    let copy = prepared.clone();
    let request = f.request.clone();
    let (events, _receiver) = mpsc::channel(1);
    let task = tokio::spawn(async move { copy.reattach(request, events).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while verifier.calls.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        tokio::time::timeout(
            Duration::from_millis(200),
            prepared.suspend(f.request.control())
        )
        .await
        .unwrap()
        .unwrap(),
        Evidence::NeverStarted
    ));
    verifier.gate.send_replace(true);
    assert!(task.await.unwrap().unwrap_err().contains("superseded"));
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    drop(prepared);
    f.close().await;
}
#[tokio::test]
async fn successful_preparation_is_inert_and_only_a_matching_committed_request_reaches_the_driver()
{
    let f = Fixture::new().await;
    let (prepared, verifier, spy) = simple(&f).await;
    assert_eq!(prepared.header().run, f.request.key.run);
    assert_eq!(prepared.launch(&f.request.node).unwrap(), &f.launch);
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    let (events, _receiver) = mpsc::channel(1);
    assert!(matches!(
        prepared.reattach(f.request.clone(), events).await.unwrap(),
        Evidence::Running
    ));
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 1);
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 2);
    f.record_completion().await;
    drop(prepared);
    f.close().await;
}
#[tokio::test]
async fn credential_readiness_layer_blocks_all_preflight_before_host_probes_or_driver_calls() {
    use agentic_delivery_manager::adapters::{authority::AuthorityProfile, environment::*};
    struct ExplicitEnvironment;
    impl EnvironmentProvider for ExplicitEnvironment {
        fn resolve(&self, _reference: String) -> PortFuture<'_, SecretEnvironment> {
            Box::pin(async {
                panic!("missing credential provider must fail before environment lookup")
            })
        }
    }
    let f = Fixture::new().await;
    let mut launch = f.launch.clone();
    launch.credential_reference = Some("explicit-credential".into());
    let authority = AuthorityProfile {
        version: 1,
        name: "operator".into(),
        executables: [(
            launch.executable.path.clone(),
            launch.executable.content.clone(),
        )]
        .into(),
        directories: [(
            launch.directory.path.clone(),
            launch.directory.identity.clone(),
        )]
        .into(),
        tools: launch.tools.clone(),
        models: [launch.model.clone().unwrap()].into(),
        anonymous_models: Default::default(),
        command_execution: false,
        credential_references: [(
            "explicit-credential".into(),
            launch.model.as_ref().unwrap().provider.clone(),
        )]
        .into(),
        environment_reference: launch.environment_reference.clone(),
        environment_keys: Default::default(),
        credential_keys: ["API_KEY".into()].into(),
        scope_profile: launch.scope_profile.clone(),
    };
    launch.authority = authority.reference().unwrap();
    let config = configuration([(f.request.node.clone(), launch)].into());
    let (registry, scope, host, spy) = dependencies(&config);
    let environments = Arc::new(
        EnvironmentPreparation::new(
            vec![authority],
            Arc::new(ExplicitEnvironment),
            None,
            EnvironmentLimits::default(),
        )
        .unwrap(),
    );
    let verifier = Arc::new(EnvironmentVerifier {
        environments,
        host: host.clone(),
    });
    assert!(
        prepare_live(
            f.store.as_ref().unwrap(),
            f.journal.clone(),
            registry,
            Some(scope),
            verifier,
            config
        )
        .await
        .is_err()
    );
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    f.close().await;
}

#[tokio::test]
async fn a_preparation_deadline_never_leaks_a_dispatchable_port() {
    let f = Fixture::new().await;
    let mut config = configuration([(f.request.node.clone(), f.launch.clone())].into());
    config.preparation_deadline = Duration::from_millis(20);
    let (registry, scope, verifier, spy) = dependencies(&config);
    verifier.gate.send_replace(false);
    let error = match prepare_live(
        f.store.as_ref().unwrap(),
        f.journal.clone(),
        registry,
        Some(scope),
        verifier,
        config,
    )
    .await
    {
        Ok(_) => panic!("stalled preparation cannot succeed"),
        Err(error) => error,
    };
    assert!(error.contains("deadline"));
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    f.close().await;
}
#[tokio::test]
async fn retained_prepared_service_requires_explicit_matching_writer_rebind_without_implicit_resume()
 {
    let mut f = Fixture::new().await;
    let (prepared, verifier, spy) = simple(&f).await;
    f.store.take().unwrap().close().await.unwrap();
    let store = RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
        .await
        .unwrap();
    let mut request = f.request.clone();
    request.epoch = store.view().state.epoch;
    let (events, _receiver) = mpsc::channel(1);
    assert!(prepared.reattach(request.clone(), events).await.is_err());
    prepared.rebind_writer(&store).await.unwrap();
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 0);
    assert!(prepared.rebind_writer(&store).await.is_err());
    assert!(prepared.inspect(f.request.control()).await.is_err());
    assert!(prepared.suspend(f.request.control()).await.is_err());
    let mut foreign = request.control();
    foreign.key.run = RunId::new("foreign").unwrap();
    assert!(prepared.inspect(foreign).await.is_err());
    let mut zero = request.control();
    zero.epoch = 0;
    assert!(prepared.suspend(zero).await.is_err());
    assert_eq!(
        spy.controls.load(Ordering::SeqCst),
        0,
        "reject stale/foreign ownership before routing to a backend"
    );
    assert_eq!(
        prepared.inspect(request.control()).await.unwrap(),
        Evidence::NeverStarted
    );
    assert_eq!(spy.controls.load(Ordering::SeqCst), 1);
    let (events, _receiver) = mpsc::channel(1);
    prepared.reattach(request, events).await.unwrap();
    assert_eq!(spy.invocations.load(Ordering::SeqCst), 1);
    assert!(verifier.calls.load(Ordering::SeqCst) >= 3);
    drop(prepared);
    store.close().await.unwrap();
    f.close().await;
}
