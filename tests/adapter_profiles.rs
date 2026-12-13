use agentic_delivery_manager::{
    adapters::{contracts::*, profiles::*, scope::*},
    runner::{fakes::FakeExecutor, ports::PortFuture},
};
use std::{collections::BTreeMap, sync::Arc};
fn launch() -> LaunchBinding {
    LaunchBinding {
        version: 1,
        project: "p".into(),
        environment: "e".into(),
        factory_fingerprint: Sha256Digest::bytes(b"f"),
        directory: DirectoryBinding {
            path: std::env::temp_dir().join("workspace"),
            identity: "dir-generation".into(),
        },
        adapter: "pi".into(),
        profile: "fixture-pi".into(),
        executable: ExecutableBinding {
            path: std::env::temp_dir().join("pi"),
            content: Sha256Digest::bytes(b"binary"),
            version: "fixture-1".into(),
        },
        model: Some(ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        }),
        tools: ["read".into()].into(),
        authority: "authority".into(),
        scope_profile: "fixture-scope".into(),
        credential_reference: Some("reference".into()),
        environment_reference: "env-reference".into(),
    }
}
fn profile() -> AdapterProfile {
    AdapterProfile {
        version: 1,
        harness: "pi".into(),
        name: "fixture-pi".into(),
        executable_version: "fixture-1".into(),
        protocol: Protocol::PiRpc,
        hosts: ["test-host".into()].into(),
        capabilities: Capabilities {
            explicit_sessions: true,
            exact_skills: true,
            attributed_outcomes: true,
            inspection: true,
            cancellation: true,
            scoped_quiescence: true,
            task_reuse: true,
        },
    }
}
struct MetadataScope(ScopeProfile);
impl ExecutionScope for MetadataScope {
    fn profile(&self) -> ScopeProfile {
        self.0.clone()
    }
    fn prepare(&self, _: OperationBinding, _: LaunchBinding) -> PortFuture<'_, ScopeReference> {
        unreachable!("metadata check cannot create a scope")
    }
    fn spawn(&self, _: ScopeReference, _: SpawnSpec) -> SpawnFuture<'_> {
        unreachable!("metadata check cannot spawn")
    }
    fn close_admission(&self, _: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        unreachable!()
    }
    fn inspect(&self, _: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        unreachable!()
    }
    fn stop(&self, _: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        unreachable!()
    }
}
fn scope() -> MetadataScope {
    MetadataScope(ScopeProfile {
        version: 1,
        name: "fixture-scope".into(),
        hosts: ["test-host".into()].into(),
        stable_identity: true,
        admission_fence: true,
        managed_descendants: true,
        quiescence_evidence: true,
        independent_stop: true,
    })
}
#[test]
fn literal_command_profile_does_not_pretend_unrelated_executables_share_a_harness_binary_version() {
    let mut profile = profile();
    profile.harness = "command".into();
    profile.name = "literal-command-v1".into();
    profile.protocol = Protocol::NativeJson;
    profile.executable_version = "native-exit-v1".into();
    profile.capabilities.explicit_sessions = false;
    profile.capabilities.exact_skills = false;
    profile.capabilities.attributed_outcomes = false;
    profile.capabilities.task_reuse = false;
    let mut launch = launch();
    launch.adapter = "command".into();
    launch.profile = profile.name.clone();
    launch.model = None;
    launch.tools.clear();
    launch.credential_reference = None;
    for version in ["program-A-version", "program-B-version"] {
        launch.executable.version = version.into();
        assert!(profile.require(&launch, "test-host", false).is_ok());
    }
    profile.capabilities.inspection = false;
    assert!(profile.require(&launch, "test-host", false).is_err());
}

#[test]
fn profiles_require_explicit_driver_host_version_capabilities_and_scope_without_effects() {
    let mut registry = AdapterRegistry::default();
    let launch = launch();
    let scope = scope();
    assert_eq!(registry.profiles().count(), 0);
    assert!(
        registry
            .require(&launch, "test-host", true, Some(&scope))
            .unwrap_err()
            .contains("unavailable")
    );
    let fake = FakeExecutor::default();
    registry
        .register(profile(), Arc::new(fake.clone()))
        .unwrap();
    assert!(
        registry
            .require(&launch, "test-host", true, None)
            .unwrap_err()
            .contains("scope")
    );
    assert!(
        registry
            .require(&launch, "other-host", true, Some(&scope))
            .is_err()
    );
    assert!(
        registry
            .require(&launch, "test-host", true, Some(&scope))
            .is_ok()
    );
    let mut changed = launch.clone();
    changed.executable.version = "different".into();
    assert!(
        registry
            .require(&changed, "test-host", true, Some(&scope))
            .is_err()
    );
    assert!(fake.starts().is_empty());
    assert!(fake.inspections().is_empty());
    assert!(fake.suspensions().is_empty());
    assert!(registry.register(profile(), Arc::new(fake)).is_err());
}
#[test]
fn pending_harnesses_never_fall_back_to_a_registered_pi_driver() {
    let fake = FakeExecutor::default();
    let mut registry = AdapterRegistry::default();
    registry
        .register(profile(), Arc::new(fake.clone()))
        .unwrap();
    for target in REQUESTED_TARGETS
        .into_iter()
        .filter(|target| target.id != "pi")
    {
        let mut request = launch();
        request.adapter = target.id.into();
        assert!(
            registry
                .require(&request, "test-host", true, Some(&scope()))
                .unwrap_err()
                .contains("unavailable"),
            "pending target {}",
            target.id
        );
        assert!(registry.driver(target.id).is_err());
    }
    assert!(fake.starts().is_empty());
    assert!(fake.reattachments().is_empty());
    assert!(fake.suspensions().is_empty());
}
#[test]
fn weak_or_unsupported_scope_profiles_cannot_supply_pause_proof() {
    let mut registry = AdapterRegistry::default();
    registry
        .register(profile(), Arc::new(FakeExecutor::default()))
        .unwrap();
    for field in 0..7 {
        let mut scope = scope();
        match field {
            0 => scope.0.version = 2,
            1 => scope.0.hosts.clear(),
            2 => scope.0.stable_identity = false,
            3 => scope.0.admission_fence = false,
            4 => scope.0.managed_descendants = false,
            5 => scope.0.quiescence_evidence = false,
            6 => scope.0.independent_stop = false,
            _ => unreachable!(),
        }
        assert!(
            registry
                .require(&launch(), "test-host", true, Some(&scope))
                .is_err(),
            "field {field}"
        );
    }
}
#[test]
fn weaker_harness_capabilities_and_unknown_profile_versions_are_rejected() {
    for field in 0..8 {
        let mut profile = profile();
        match field {
            0 => profile.version = 2,
            1 => profile.capabilities.explicit_sessions = false,
            2 => profile.capabilities.exact_skills = false,
            3 => profile.capabilities.attributed_outcomes = false,
            4 => profile.capabilities.inspection = false,
            5 => profile.capabilities.cancellation = false,
            6 => profile.capabilities.scoped_quiescence = false,
            7 => profile.capabilities.task_reuse = false,
            _ => unreachable!(),
        }
        assert!(
            profile.require(&launch(), "test-host", true).is_err(),
            "field {field}"
        );
        if field == 7 {
            assert!(profile.require(&launch(), "test-host", false).is_ok());
        }
    }
    let invalid = serde_json::to_string(&profile()).unwrap().replacen(
        "\"version\":1",
        "\"version\":1,\"surprise\":true",
        1,
    );
    assert!(serde_json::from_str::<AdapterProfile>(&invalid).is_err());
}
#[test]
fn research_inventory_is_not_registration_or_an_extra_cursor_target() {
    assert_eq!(REQUESTED_TARGETS.len(), 10);
    assert_eq!(AdapterRegistry::default().profiles().count(), 0);
    let ids: std::collections::BTreeSet<_> = REQUESTED_TARGETS.iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), 10);
    assert!(ids.contains("grok-build"));
    assert!(!ids.contains("cursor"));
    for name in ids {
        assert!(AdapterRegistry::default().driver(name).is_err());
    }
}
#[test]
fn secret_launch_data_is_redacted_and_validated() {
    let env = SecretEnvironment::new(BTreeMap::from([(
        "TOKEN".into(),
        "never-print-this".into(),
    )]))
    .unwrap();
    assert!(!format!("{env:?}").contains("never-print-this"));
    let spec = SpawnSpec {
        argv0: "private-program".into(),
        executable: std::env::temp_dir().join("private-program"),
        arguments: vec!["private prompt".into()],
        directory: std::env::temp_dir(),
        environment: env,
    };
    let debug = format!("{spec:?}");
    assert!(!debug.contains("private prompt"));
    assert!(!debug.contains("never-print-this"));
    assert_eq!(spec.environment.into_values()["TOKEN"], "never-print-this");
    for (key, value) in [("", "x"), ("a=b", "x"), ("valid", "x\0y")] {
        assert!(SecretEnvironment::new(BTreeMap::from([(key.into(), value.into())])).is_err());
    }
}
#[test]
fn structural_validation_does_not_require_a_registered_harness() {
    let temp = tempfile::tempdir().unwrap();
    let adm = temp.path().join(".adm");
    std::fs::create_dir_all(adm.join("agents")).unwrap();
    std::fs::create_dir_all(adm.join("workflows")).unwrap();
    std::fs::write(
        adm.join("project.toml"),
        "schema_version = 1\nname = 'arbitrary'\n",
    )
    .unwrap();
    std::fs::write(
        adm.join("agents/a.yaml"),
        "id: a\nharness: never-installed-custom-harness\ninstructions: Do the task\n",
    )
    .unwrap();
    std::fs::write(adm.join("workflows/a.py"),"from adm import workflow, agent, route, terminal\nworkflow('a','agent',[agent('agent','a',['done']), terminal('done','Done','succeeded')],[route('agent','done','done')])").unwrap();
    let frozen = agentic_delivery_manager::load_factory(temp.path()).unwrap();
    assert_eq!(frozen.agents["a"].harness, "never-installed-custom-harness");
    assert!(!adm.join("run.sqlite3").exists());
    assert!(!adm.join("adapter.sqlite3").exists());
}
