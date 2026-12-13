use agentic_delivery_manager::{
    adapters::{
        authority::AuthorityProfile, contracts::*, environment::*, host::HostIdentityVerifier,
        preflight::LiveConfiguration, profiles::*, scope::*,
    },
    load_factory,
    run_store::RunStore,
    runner::{ports::*, records::*},
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
#[derive(Default)]
struct NeverCalled(AtomicUsize);
impl NeverCalled {
    fn touched(&self) -> ! {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("offline paths invoked a live integration")
    }
}
impl EnvironmentProvider for NeverCalled {
    fn resolve(&self, _reference: String) -> PortFuture<'_, SecretEnvironment> {
        self.touched()
    }
}
impl CredentialProvider for NeverCalled {
    fn resolve(&self, _reference: String, _provider: String) -> PortFuture<'_, SecretEnvironment> {
        self.touched()
    }
}
impl HostIdentityVerifier for NeverCalled {
    fn verify(&self, _launch: LaunchBinding) -> PortFuture<'_, ()> {
        self.touched()
    }
}
impl ExecutionScope for NeverCalled {
    fn profile(&self) -> ScopeProfile {
        self.touched()
    }
    fn prepare(
        &self,
        _binding: OperationBinding,
        _launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        self.touched()
    }
    fn spawn(&self, _scope: ScopeReference, _spec: SpawnSpec) -> SpawnFuture<'_> {
        self.touched()
    }
    fn inspect(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.touched()
    }
    fn close_admission(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.touched()
    }
    fn stop(&self, _scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.touched()
    }
}
impl LiveDriver for NeverCalled {
    fn bind_prepared(
        &self,
        _: agentic_delivery_manager::adapters::ledger::OperationRecord,
    ) -> Result<()> {
        self.touched()
    }
}
impl ExecutionPort for NeverCalled {
    fn start(
        &self,
        _request: DispatchRequest,
        _events: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.touched()
    }
    fn reattach(
        &self,
        _request: DispatchRequest,
        _events: tokio::sync::mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        self.touched()
    }
    fn inspect(&self, _control: ExecutionControl) -> ControlFuture {
        self.touched()
    }
    fn suspend(&self, _control: ExecutionControl) -> ControlFuture {
        self.touched()
    }
}
#[tokio::test]
async fn live_configuration_exists_but_factory_cli_loading_and_read_only_inspection_remain_inert() {
    let calls = Arc::new(NeverCalled::default());
    let project = std::path::Path::new("examples/proposal-factory");
    let factory = load_factory(project).unwrap();
    let fingerprint = factory.fingerprint().unwrap();
    let header = FrozenRun::new(
        factory,
        "proposal-delivery",
        RunId::new("offline-run").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = RunStore::create(root.path(), header.clone()).await.unwrap();
    let executable = ExecutableBinding {
        path: root.path().join("MISSING-NEVER-PROBED-PI"),
        content: Sha256Digest::bytes(b"not installed"),
        version: "fixture".into(),
    };
    let directory = DirectoryBinding {
        path: root.path().to_owned(),
        identity: "unprobed-directory".into(),
    };
    let model = ModelBinding {
        provider: "provider".into(),
        model: "model".into(),
    };
    let authority = AuthorityProfile {
        version: 1,
        name: "explicit but unused".into(),
        executables: [(executable.path.clone(), executable.content.clone())].into(),
        directories: [(directory.path.clone(), directory.identity.clone())].into(),
        tools: ["read".into()].into(),
        models: [model.clone()].into(),
        anonymous_models: Default::default(),
        command_execution: true,
        credential_references: [("unused-credentials".into(), "provider".into())].into(),
        environment_reference: "unused-environment".into(),
        environment_keys: Default::default(),
        credential_keys: ["API_KEY".into()].into(),
        scope_profile: "unused-scope".into(),
    };
    let reference = authority.reference().unwrap();
    let _environments = EnvironmentPreparation::new(
        vec![authority],
        calls.clone(),
        Some(calls.clone()),
        EnvironmentLimits::default(),
    )
    .unwrap();
    let _scope: Arc<dyn ExecutionScope> = calls.clone();
    let _identities: Arc<dyn HostIdentityVerifier> = calls.clone();
    let mut launches = BTreeMap::new();
    for node in &header.graph().nodes {
        let adapter = match node {
            agentic_delivery_manager::model::Node::Agent { agent, .. } => {
                header.factory.agents[agent].harness.clone()
            }
            agentic_delivery_manager::model::Node::Command { .. } => "command".into(),
            _ => continue,
        };
        let agent = adapter != "command";
        launches.insert(
            node.id().into(),
            LaunchBinding {
                version: 1,
                project: header.project.clone(),
                environment: header.environment.clone(),
                factory_fingerprint: header.fingerprint.clone().try_into().unwrap(),
                directory: directory.clone(),
                adapter,
                profile: "fixture".into(),
                executable: executable.clone(),
                model: agent.then(|| model.clone()),
                tools: if agent {
                    ["read".into()].into()
                } else {
                    Default::default()
                },
                authority: reference.clone(),
                scope_profile: "unused-scope".into(),
                credential_reference: agent.then(|| "unused-credentials".into()),
                environment_reference: "unused-environment".into(),
            },
        );
    }
    let _configuration = LiveConfiguration {
        host: "fixture-host".into(),
        launches,
        preparation_deadline: Duration::from_secs(1),
        max_records: 100,
    };
    let mut registry = AdapterRegistry::default();
    for harness in ["pi", "command"] {
        registry
            .register(
                AdapterProfile {
                    version: 1,
                    harness: harness.into(),
                    name: "fixture".into(),
                    executable_version: "fixture".into(),
                    protocol: if harness == "pi" {
                        Protocol::PiRpc
                    } else {
                        Protocol::NativeJson
                    },
                    hosts: ["fixture-host".into()].into(),
                    capabilities: Capabilities {
                        explicit_sessions: true,
                        exact_skills: true,
                        attributed_outcomes: true,
                        inspection: true,
                        cancellation: true,
                        scoped_quiescence: true,
                        task_reuse: true,
                    },
                },
                calls.clone(),
            )
            .unwrap();
    }
    assert_eq!(
        load_factory(project).unwrap().fingerprint().unwrap(),
        fingerprint
    );
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_adm"))
        .args([
            "factory",
            "validate",
            "--project",
            project.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let inspected = RunStore::inspect(root.path(), &header.run).await.unwrap();
    assert_eq!(inspected.header.fingerprint, fingerprint);
    assert_eq!(calls.0.load(Ordering::SeqCst), 0);
    assert_eq!(registry.profiles().count(), 2);
    for name in [
        "adapter.sqlite3",
        "adapter-writer.lock",
        "adapter-resources-v1",
        "pi-state-v1",
    ] {
        assert!(
            !store.directory().join(name).exists(),
            "offline path created {name}"
        );
    }
    assert!(!executable.path.exists());
    store.close().await.unwrap();
}
