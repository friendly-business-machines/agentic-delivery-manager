use agentic_delivery_manager::{
    adapters::contracts::*,
    model::{SessionPolicy, Skill},
    runner::{ports::*, records::*},
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

fn request() -> DispatchRequest {
    DispatchRequest {
        key: OperationKey {
            run: RunId::new("run").unwrap(),
            operation: OperationId::new("op").unwrap(),
        },
        visit: VisitId::new("visit").unwrap(),
        epoch: 1,
        node: "review".into(),
        context: VisitContext {
            proposal: ProposalId::new("proposal").unwrap(),
            task: Some(TaskId::new("task").unwrap()),
        },
        lineage: vec![Branch {
            fork: "fork".into(),
            entry: "left".into(),
        }],
        kind: RequestKind::Agent {
            agent: "reviewer".into(),
            harness: "pi".into(),
            instructions: "Review the files".into(),
            outcomes: vec!["approved".into(), "changes".into()],
            policy: SessionPolicy::ReuseTask,
            session: SessionId::new("session").unwrap(),
            skills: BTreeMap::from([(
                "review".into(),
                Arc::new(Skill {
                    name: "review".into(),
                    description: "Review code".into(),
                    instructions: "Read the changes".into(),
                    metadata: serde_json::json!({"name":"review","description":"Review code"}),
                    source: "skills/review/SKILL.md".into(),
                    files: BTreeMap::from([
                        ("SKILL.md".into(), b"review".to_vec()),
                        ("binary".into(), vec![0, 255, 1]),
                    ]),
                }),
            )]),
        },
    }
}
fn root(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}
fn launch() -> LaunchBinding {
    LaunchBinding {
        version: 1,
        project: "project".into(),
        environment: "host".into(),
        factory_fingerprint: Sha256Digest::bytes(b"factory"),
        directory: DirectoryBinding {
            path: root("work"),
            identity: "directory-instance".into(),
        },
        adapter: "pi".into(),
        profile: "pi-rpc-1.6.1".into(),
        executable: ExecutableBinding {
            path: root("pi"),
            content: Sha256Digest::bytes(b"pi binary"),
            version: "1.6.1".into(),
        },
        model: Some(ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        }),
        tools: ["read".into(), "edit".into()].into(),
        authority: "scoped-authority".into(),
        scope_profile: "trusted-scope-profile".into(),
        credential_reference: Some("provider-key-reference".into()),
        environment_reference: "child-env-policy".into(),
    }
}
#[test]
fn replacement_epoch_preserves_canonical_operation_identity() {
    let req = request();
    let launch = launch();
    let original = OperationBinding::bind(&req, &launch).unwrap();
    let encoded = serde_json::to_string(&original).unwrap();
    let restored: OperationBinding = serde_json::from_str(&encoded).unwrap();
    assert_eq!(original, restored);
    let mut replacement = req.clone();
    replacement.epoch = 8;
    let updated = restored.reattach(&replacement, &launch).unwrap();
    assert_eq!(updated.key(), original.key());
    assert_eq!(updated.visit(), original.visit());
    assert_eq!(updated.request_digest(), original.request_digest());
    assert_eq!(updated.launch_digest(), original.launch_digest());
    assert_eq!(updated.epoch(), 8);
    assert_eq!(original.epoch(), 1);
    assert!(updated.reattach(&replacement, &launch).is_err());
    assert!(updated.reattach(&req, &launch).is_err());
}
#[test]
fn every_request_authority_change_is_refused_without_mutating_the_binding() {
    let req = request();
    let profile = launch();
    let original = OperationBinding::bind(&req, &profile).unwrap();
    for field in 0..16 {
        let mut next = req.clone();
        next.epoch = 2;
        match field {
            0 => next.context.task = Some(TaskId::new("other-task").unwrap()),
            1 => next.context.proposal = ProposalId::new("other-proposal").unwrap(),
            2 => next.lineage[0].entry = "other-branch".into(),
            3 => next.node = "other-node".into(),
            4 => next.visit = VisitId::new("other-visit").unwrap(),
            5 => next.key.operation = OperationId::new("other-op").unwrap(),
            6 => next.key.run = RunId::new("other-run").unwrap(),
            _ => {
                let RequestKind::Agent {
                    agent,
                    harness,
                    instructions,
                    outcomes,
                    skills,
                    policy,
                    session,
                } = &mut next.kind
                else {
                    unreachable!()
                };
                match field {
                    7 => *agent = "different-agent".into(),
                    8 => *harness = "codex".into(),
                    9 => *instructions = "Other instructions".into(),
                    10 => outcomes.push("new-route".into()),
                    11 => skills.clear(),
                    12 => *policy = SessionPolicy::Fresh,
                    13 => *session = SessionId::new("other-session").unwrap(),
                    14 => {
                        Arc::make_mut(skills.get_mut("review").unwrap())
                            .files
                            .get_mut("binary")
                            .unwrap()[0] = 42
                    }
                    15 => {
                        Arc::make_mut(skills.get_mut("review").unwrap()).metadata =
                            serde_json::json!({"allowed-tools":["bash"]})
                    }
                    _ => unreachable!(),
                }
            }
        }
        assert!(original.reattach(&next, &profile).is_err(), "field {field}");
        assert_eq!(original, OperationBinding::bind(&req, &profile).unwrap());
    }
}
#[test]
fn launch_digest_binds_model_policy_cwd_binary_credentials_and_environment_references() {
    let req = request();
    let profile = launch();
    let original = OperationBinding::bind(&req, &profile).unwrap();
    let mut replacement = req.clone();
    replacement.epoch = 2;
    for field in 0..16 {
        let mut next = profile.clone();
        match field {
            0 => next.project = "other".into(),
            1 => next.environment = "other".into(),
            2 => next.factory_fingerprint = Sha256Digest::bytes(b"other"),
            3 => next.directory.path = root("other-directory"),
            4 => next.directory.identity = "replaced-directory".into(),
            5 => next.profile = "other-profile".into(),
            6 => next.adapter = "other-adapter".into(),
            7 => next.executable.path = root("other-pi"),
            8 => next.executable.content = Sha256Digest::bytes(b"other binary"),
            9 => next.executable.version = "other-version".into(),
            10 => next.model.as_mut().unwrap().model = "other-model".into(),
            11 => {
                next.tools.insert("bash".into());
            }
            12 => next.authority = "more-permission".into(),
            13 => next.scope_profile = "different-scope".into(),
            14 => next.credential_reference = Some("different-reference".into()),
            15 => next.environment_reference = "different-env".into(),
            _ => unreachable!(),
        }
        assert_ne!(profile.digest().unwrap(), next.digest().unwrap());
        assert!(
            original.reattach(&replacement, &next).is_err(),
            "field {field}"
        );
    }
}
#[test]
fn malformed_request_and_profile_bindings_fail_before_any_host_io() {
    let temp = tempfile::tempdir().unwrap();
    let mut profile = launch();
    profile.executable.path = temp.path().join("not-installed-pi");
    let mut req = request();
    req.epoch = 0;
    assert!(OperationBinding::bind(&req, &profile).is_err());
    req.epoch = 1;
    let RequestKind::Agent { outcomes, .. } = &mut req.kind else {
        unreachable!()
    };
    outcomes.push("approved".into());
    assert!(OperationBinding::bind(&req, &profile).is_err());
    let mut relative = profile.clone();
    relative.directory.path = "relative".into();
    assert!(relative.digest().is_err());
    let mut bad = profile.clone();
    bad.version = 99;
    assert!(bad.digest().is_err());
    let mut bad = profile.clone();
    bad.directory.path = root("work").join("..");
    assert!(bad.digest().is_err());
    let mut bad = profile.clone();
    bad.authority = "".into();
    assert!(bad.digest().is_err());
    assert!(
        !profile.executable.path.exists(),
        "binding does not probe or install its absent executable"
    );
}
#[test]
fn command_arguments_are_bound_literally() {
    let mut req = request();
    req.kind = RequestKind::Command {
        argv: vec!["explicit-executable".into(), "a;$(b)".into()],
    };
    let mut profile = launch();
    profile.adapter = "command".into();
    profile.model = None;
    let original = OperationBinding::bind(&req, &profile).unwrap();
    req.epoch = 2;
    assert!(original.reattach(&req, &profile).is_ok());
    let RequestKind::Command { argv } = &mut req.kind else {
        unreachable!()
    };
    argv[1] = "changed".into();
    assert!(original.reattach(&req, &profile).is_err());
}
#[test]
fn digest_is_canonical_checked_and_sensitive_to_resource_bytes() {
    assert_eq!(
        Sha256Digest::bytes(b"abc").as_str(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    for invalid in [
        "".to_owned(),
        "0".repeat(63),
        "A".repeat(64),
        "g".repeat(64),
    ] {
        assert!(Sha256Digest::try_from(invalid).is_err());
    }
    let req = request();
    let profile = launch();
    let first = OperationBinding::bind(&req, &profile).unwrap();
    let mut next = req.clone();
    let RequestKind::Agent { skills, .. } = &mut next.kind else {
        unreachable!()
    };
    Arc::make_mut(skills.get_mut("review").unwrap()).metadata =
        serde_json::from_str(r#"{"description":"Review code","name":"review"}"#).unwrap();
    assert_eq!(
        first.request_digest(),
        OperationBinding::bind(&next, &profile)
            .unwrap()
            .request_digest()
    );
    let json = serde_json::to_string(&profile).unwrap();
    let bad = json.replacen("\"version\":1", "\"version\":1,\"unexpected\":true", 1);
    assert!(serde_json::from_str::<LaunchBinding>(&bad).is_err());
}
