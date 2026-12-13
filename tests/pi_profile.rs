#[cfg(unix)]
#[path = "support/protocol_fixture.rs"]
mod fixture;
use agentic_delivery_manager::adapters::{contracts::*, pi::profile::*, scope::SecretEnvironment};
use std::{collections::BTreeMap, path::PathBuf};
fn input() -> (LaunchBinding, PiLayout) {
    let root = std::env::temp_dir().join("owned-pi-profile");
    let layout = PiLayout {
        root: root.clone(),
        agent: root.join("agent"),
        sessions: root.join("sessions"),
        home: root.join("home"),
    };
    let launch = LaunchBinding {
        version: 1,
        project: "project".into(),
        environment: "environment".into(),
        factory_fingerprint: Sha256Digest::bytes(b"factory"),
        directory: DirectoryBinding {
            path: std::env::temp_dir(),
            identity: "directory".into(),
        },
        adapter: "pi".into(),
        profile: PROFILE_NAME.into(),
        executable: ExecutableBinding {
            path: std::env::temp_dir().join("unlaunched-pi"),
            content: Sha256Digest::bytes(b"fixture"),
            version: NATIVE_VERSION.into(),
        },
        model: Some(ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        }),
        tools: ["read".into(), "grep".into()].into(),
        authority: "authority".into(),
        scope_profile: "scope".into(),
        credential_reference: Some("credential-ref".into()),
        environment_reference: "env-ref".into(),
    };
    (launch, layout)
}
fn expectation() -> SessionExpectation {
    SessionExpectation {
        id: "session".into(),
        directory: PathBuf::from("/owned/sessions"),
        file: None,
        model: ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        },
    }
}
#[test]
fn subscription_profile_binds_low_thinking_and_refuses_tools_or_other_providers() {
    let (mut launch, layout) = input();
    let baseline = launch.digest().unwrap();
    launch.profile = OAUTH_LOW_PROFILE.into();
    launch.tools.clear();
    launch.model.as_mut().unwrap().provider = "openai-codex".into();
    assert_ne!(baseline, launch.digest().unwrap());
    let profile = PiRpcProfile::for_launch(&launch).unwrap();
    let arguments = profile.arguments(&launch, &layout, "session", &[]).unwrap();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["--thinking", "low"])
    );
    assert!(arguments.contains(&"--no-tools".into()));
    assert!(
        profile
            .arguments(
                &{
                    let mut bad = launch.clone();
                    bad.tools.insert("bash".into());
                    bad
                },
                &layout,
                "session",
                &[]
            )
            .is_err()
    );
    assert!(
        profile
            .arguments(
                &{
                    let mut bad = launch.clone();
                    bad.model.as_mut().unwrap().provider = "openai".into();
                    bad
                },
                &layout,
                "session",
                &[]
            )
            .is_err()
    );
    assert!(
        profile
            .arguments(
                &{
                    let mut bad = launch;
                    bad.credential_reference = None;
                    bad
                },
                &layout,
                "session",
                &[]
            )
            .is_err()
    );
}
#[cfg(unix)]
#[tokio::test]
async fn ignored_low_thinking_is_refused_before_any_workflow_prompt() {
    use agentic_delivery_manager::adapters::{skills::*, transport::TransportOptions};
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let resources = materialize(
        root.path(),
        BTreeMap::new(),
        PathHost::Unix,
        MaterializationLimits::default(),
    )
    .await
    .unwrap();
    let (peer, _events, owner) =
        fixture::attached_mode(TransportOptions::default(), "profile-good");
    let error = PiRpcProfile::oauth_low()
        .handshake(
            &peer,
            &expectation(),
            &resources,
            &[],
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap_err();
    assert!(error.contains("low thinking"));
    assert_eq!(
        owner.close().await.unwrap().exit.unwrap().code,
        Some(0),
        "fixture panics if any workflow prompt reaches it"
    );
}
#[test]
fn profile_refuses_unknown_versions_and_missing_settlement_resource_or_control_contracts() {
    let profile = PiRpcProfile::baseline();
    let (launch, _) = input();
    profile.validate().unwrap();
    profile
        .check_version(&launch.executable, b"1.6.1\n")
        .unwrap();
    profile
        .check_version(&launch.executable, b"1.6.1\r\n")
        .unwrap();
    for version in [
        b"1.5.0\n".as_slice(),
        b"1.7.0\n",
        b"pi version 1.6.1",
        b"1.6.1\nextra",
    ] {
        assert!(profile.check_version(&launch.executable, version).is_err());
    }
    assert!(
        profile
            .check_version(&launch.executable, &vec![b' '; 4097])
            .is_err()
    );
    let data: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/pi/1.6.1/profile.json")).unwrap();
    for feature in [
        "agent_settled",
        "resource_provenance",
        "explicit_sessions",
        "clear_queue",
        "abort_waits_idle",
        "abort_retry",
    ] {
        let mut missing = data.clone();
        missing["features"][feature] = serde_json::json!(false);
        let candidate: PiRpcProfile = serde_json::from_value(missing).unwrap();
        assert!(candidate.validate().is_err(), "{feature}");
    }
    let metadata = profile.adapter_profile().unwrap();
    assert_eq!(metadata.executable_version, "1.6.1");
    assert!(metadata.capabilities.scoped_quiescence);
    assert!(metadata.hosts.contains("linux"));
    assert!(!metadata.hosts.contains("windows"));
}
#[test]
fn explicit_flags_disable_ambient_resources_and_never_put_credentials_or_prompts_in_argv() {
    let profile = PiRpcProfile::baseline();
    let (launch, layout) = input();
    let selected = layout.root.join("captured skill/SKILL.md");
    let args = profile
        .arguments(
            &launch,
            &layout,
            "adm-session-1",
            std::slice::from_ref(&selected),
        )
        .unwrap();
    for flag in [
        "--no-extensions",
        "--no-mcp",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-context-files",
        "--no-approve",
        "--offline",
        "--session-id",
        "--session-dir",
        "--provider",
        "--model",
    ] {
        assert!(args.iter().any(|arg| arg == flag), "{flag}");
    }
    assert!(!args.iter().any(|arg| {
        [
            "--approve",
            "--api-key",
            "--continue",
            "--resume",
            "--no-session",
        ]
        .contains(&arg.as_str())
    }));
    assert_eq!(
        args.iter().filter(|arg| arg.as_str() == "--skill").count(),
        1
    );
    assert!(args.contains(&selected.to_str().unwrap().to_owned()));
    for tool in [
        "*",
        "+bash",
        "-write",
        "read,bash",
        "codemode",
        "mcp__server__*",
    ] {
        let mut changed = launch.clone();
        changed.tools = [tool.into()].into();
        assert!(
            profile
                .arguments(&changed, &layout, "session", &[])
                .is_err(),
            "{tool}"
        );
    }
    let mut no_tools = launch;
    no_tools.tools.clear();
    let args = profile
        .arguments(&no_tools, &layout, "session", &[])
        .unwrap();
    assert!(args.contains(&"--no-tools".into()));
    assert!(!args.contains(&"--skill".into()));
}
#[test]
fn managed_environment_and_settings_disable_incidental_network_and_idle_cache_warming() {
    let (_launch, layout) = input();
    let secret = "PRIVATE-CREDENTIAL-ONLY-IN-ENV";
    let environment = layout
        .environment(
            SecretEnvironment::new(
                [
                    ("API_KEY".into(), secret.into()),
                    ("PATH".into(), "/explicit/bin".into()),
                ]
                .into(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(!format!("{environment:?}").contains(secret));
    let values = environment.into_values();
    assert_eq!(values["API_KEY"], secret);
    assert_eq!(values["PI_OFFLINE"], "1");
    assert_eq!(values["PI_SKIP_VERSION_CHECK"], "1");
    assert_eq!(values["PI_TELEMETRY"], "0");
    assert_eq!(PathBuf::from(&values["HOME"]), layout.home);
    assert_eq!(PathBuf::from(&values["PI_CODING_AGENT_DIR"]), layout.agent);
    let settings = managed_settings();
    assert_eq!(settings["cacheWarming"], "off");
    assert_eq!(settings["retry"]["enabled"], false);
    assert_eq!(settings["retry"]["provider"]["maxRetries"], 0);
    assert_eq!(settings["compaction"]["enabled"], false);
    assert_eq!(settings["defaultProjectTrust"], "never");
    for kind in ["packages", "extensions", "skills", "prompts", "themes"] {
        assert!(settings[kind].as_array().unwrap().is_empty());
    }
    assert!(!settings.to_string().contains(secret));
    for key in ["PI_SELF_UPDATE_COMMAND", "NODE_OPTIONS"] {
        assert!(
            layout
                .environment(
                    SecretEnvironment::new([(key.into(), "NEVER_EXECUTE".into())].into()).unwrap()
                )
                .is_err()
        );
    }
}
#[test]
fn owned_layout_sessions_and_state_reject_aliases_foreign_models_and_active_or_queued_work() {
    let (_, layout) = input();
    layout.validate().unwrap();
    let mut invalid = layout.clone();
    invalid.agent = layout.root.clone();
    assert!(invalid.validate().is_err());
    invalid = layout.clone();
    invalid.sessions = layout.agent.join("nested");
    assert!(invalid.validate().is_err());
    for id in [
        "",
        "../session",
        "-leading",
        "trailing-",
        "space id",
        "native/id",
    ] {
        assert!(validate_session_id(id).is_err());
    }
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/pi/1.6.1/get-state.json")).unwrap();
    let state: State = serde_json::from_value(raw["data"].clone()).unwrap();
    state.require(&expectation()).unwrap();
    assert!(!format!("{state:?}").contains("Fixture model"));
    for mode in ["session", "file", "model", "active", "compacting", "queue"] {
        let mut state = state.clone();
        match mode {
            "session" => state.session_id = "another-session".into(),
            "file" => state.session_file = "/owned/sessions/../foreign.jsonl".into(),
            "model" => state.model["id"] = serde_json::json!("fuzzy-model"),
            "active" => state.is_streaming = true,
            "compacting" => state.is_compacting = true,
            _ => state.pending_message_count = 1,
        }
        assert!(state.require(&expectation()).is_err(), "{mode}");
    }
}
#[cfg(unix)]
#[tokio::test]
async fn native_profile_setup_probes_controls_resources_and_state_without_workflow_prompts() {
    use agentic_delivery_manager::adapters::{skills::*, transport::TransportOptions};
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let resources = materialize(
        root.path(),
        BTreeMap::new(),
        PathHost::Unix,
        MaterializationLimits::default(),
    )
    .await
    .unwrap();
    let (peer, _events, owner) =
        fixture::attached_mode(TransportOptions::default(), "profile-good");
    let result = PiRpcProfile::baseline()
        .handshake(
            &peer,
            &expectation(),
            &resources,
            &[],
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap();
    assert_eq!(result.state.session_id, "session");
    assert!(!result.state.auto_compaction_enabled);
    assert_eq!(result.inventory.snapshot().count(), 0);
    assert_eq!(owner.close().await.unwrap().exit.unwrap().code, Some(0));
    // Also exercise the default attached constructor in this shared fixture module.
    let (_peer, _events, owner) = fixture::attached(TransportOptions::default());
    owner.close().await.unwrap();
}
#[cfg(unix)]
#[tokio::test]
async fn missing_native_controls_resources_or_identity_features_refuse_setup_before_any_prompt() {
    use agentic_delivery_manager::adapters::{skills::*, transport::TransportOptions};
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let resources = materialize(
        root.path(),
        BTreeMap::new(),
        PathHost::Unix,
        MaterializationLimits::default(),
    )
    .await
    .unwrap();
    for mode in [
        "profile-no-state",
        "profile-no-queue",
        "profile-no-abort",
        "profile-no-resources",
        "profile-bad-session",
        "profile-bad-model",
        "profile-active",
        "profile-queued",
        "profile-ignored-compaction",
    ] {
        let (peer, _events, owner) = fixture::attached_mode(TransportOptions::default(), mode);
        let error = PiRpcProfile::baseline()
            .handshake(
                &peer,
                &expectation(),
                &resources,
                &[],
                std::time::Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert!(!error.contains("PRIVATE-NATIVE-ERROR"), "{mode}");
        assert_eq!(
            owner.close().await.unwrap().exit.unwrap().code,
            Some(0),
            "profile fixture panics if a prompt is submitted"
        );
    }
}
