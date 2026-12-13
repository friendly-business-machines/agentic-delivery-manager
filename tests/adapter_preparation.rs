#[cfg(unix)]
mod unix {
    use agentic_delivery_manager::{
        adapters::{
            authority::*, contracts::*, environment::*, host::*, preflight::PreparationVerifier,
            preparation::*, scope::SecretEnvironment, skills::*,
        },
        load_factory,
        runner::{ports::PortFuture, records::*},
    };
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    struct Environment(AtomicUsize);
    impl EnvironmentProvider for Environment {
        fn resolve(&self, reference: String) -> PortFuture<'_, SecretEnvironment> {
            Box::pin(async move {
                assert_eq!(reference, "environment-ref");
                self.0.fetch_add(1, Ordering::SeqCst);
                SecretEnvironment::new(Default::default())
            })
        }
    }
    struct World {
        root: tempfile::TempDir,
        cwd: tempfile::TempDir,
        header: Arc<FrozenRun>,
        witness: DirectoryWitness,
        executable: ExecutableBinding,
        marker: PathBuf,
        launch: LaunchBinding,
        environments: Arc<EnvironmentPreparation>,
        calls: Arc<Environment>,
    }
    fn world() -> World {
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let marker = root.path().join("EXECUTION-MUST-NOT-HAPPEN");
        let executable_path = root.path().join("fixture-program");
        std::fs::write(
            &executable_path,
            format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&executable_path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let executable = capture_executable(&executable_path, "fixture-version", 4096).unwrap();
        let witness = DirectoryWitness::capture(cwd.path()).unwrap();
        let factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        let header = Arc::new(
            FrozenRun::new(
                factory,
                "proposal-delivery",
                RunId::new("run").unwrap(),
                ProposalId::new("proposal").unwrap(),
                "project",
                "environment",
            )
            .unwrap(),
        );
        let model = ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        };
        let policy = AuthorityProfile {
            version: 1,
            name: "reviewed policy".into(),
            executables: [(executable.path.clone(), executable.content.clone())].into(),
            directories: [(
                witness.binding().path.clone(),
                witness.binding().identity.clone(),
            )]
            .into(),
            tools: ["read".into()].into(),
            models: [model.clone()].into(),
            anonymous_models: [model.clone()].into(),
            command_execution: false,
            credential_references: Default::default(),
            environment_reference: "environment-ref".into(),
            environment_keys: Default::default(),
            credential_keys: Default::default(),
            scope_profile: "scope".into(),
        };
        let launch = LaunchBinding {
            version: 1,
            project: header.project.clone(),
            environment: header.environment.clone(),
            factory_fingerprint: header.fingerprint.clone().try_into().unwrap(),
            directory: witness.binding().clone(),
            adapter: "pi".into(),
            profile: "fixture".into(),
            executable: executable.clone(),
            model: Some(model),
            tools: ["read".into()].into(),
            authority: policy.reference().unwrap(),
            scope_profile: "scope".into(),
            credential_reference: None,
            environment_reference: "environment-ref".into(),
        };
        let calls = Arc::new(Environment(AtomicUsize::new(0)));
        let environments = Arc::new(
            EnvironmentPreparation::new(
                vec![policy],
                calls.clone(),
                None,
                EnvironmentLimits::default(),
            )
            .unwrap(),
        );
        World {
            root,
            cwd,
            header,
            witness,
            executable,
            marker,
            launch,
            environments,
            calls,
        }
    }
    fn identities(w: &World) -> Arc<LocalIdentityVerifier> {
        Arc::new(
            LocalIdentityVerifier::new(vec![w.witness.clone()], vec![w.executable.clone()], 4096)
                .unwrap(),
        )
    }
    #[tokio::test]
    async fn real_identity_checks_are_read_only_and_detect_binary_or_directory_replacement_not_normal_edits()
     {
        let w = world();
        let identity = identities(&w);
        identity.verify(w.launch.clone()).await.unwrap();
        assert!(!w.marker.exists());
        std::fs::write(
            w.cwd.path().join("ordinary-repository-edit"),
            b"expected changes",
        )
        .unwrap();
        identity.verify(w.launch.clone()).await.unwrap();
        let original = std::fs::read(&w.executable.path).unwrap();
        std::fs::write(&w.executable.path, b"changed executable").unwrap();
        assert!(
            identity
                .verify(w.launch.clone())
                .await
                .unwrap_err()
                .contains("changed")
        );
        std::fs::write(&w.executable.path, original).unwrap();
        identity.verify(w.launch.clone()).await.unwrap();
        let saved = w.root.path().join("original-cwd");
        std::fs::rename(w.cwd.path(), &saved).unwrap();
        std::fs::create_dir(w.cwd.path()).unwrap();
        assert!(identity.verify(w.launch.clone()).await.is_err());
        assert!(!w.marker.exists());
    }
    #[tokio::test]
    async fn executable_alias_identity_preserves_argv_zero_name_and_does_not_probe_by_running_it() {
        let w = world();
        let alias = w.root.path().join("cargo");
        symlink(&w.executable.path, &alias).unwrap();
        let captured = capture_executable(&alias, "approved-wrapper", 4096).unwrap();
        assert_eq!(captured.path.file_name().unwrap(), "cargo");
        assert_eq!(captured.content, w.executable.content);
        assert!(!w.marker.exists());
        assert!(capture_executable(&alias, "approved-wrapper", 1).is_err());
        assert!(capture_executable(&alias, "approved-wrapper", 0).is_err());
        let other = w.root.path().join("other-target");
        std::fs::write(&other, b"different bytes").unwrap();
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_file(&alias).unwrap();
        symlink(&other, &alias).unwrap();
        assert_ne!(
            capture_executable(&alias, "approved-wrapper", 4096)
                .unwrap()
                .content,
            captured.content
        );
        assert!(!w.marker.exists());
    }
    #[tokio::test]
    async fn configured_preparation_binds_frozen_resources_and_explicit_environment_without_launching()
     {
        let w = world();
        let resources =
            materialize_workflow(w.root.path(), &w.header, MaterializationLimits::default())
                .await
                .unwrap();
        let configured = ConfiguredPreparation::new(
            w.header.clone(),
            resources,
            w.environments.clone(),
            identities(&w),
        )
        .await
        .unwrap();
        assert_eq!(w.calls.0.load(Ordering::SeqCst), 0);
        let node = w
            .header
            .graph()
            .node(&w.header.graph().entry)
            .unwrap()
            .clone();
        configured
            .verify(w.header.clone(), node.clone(), w.launch.clone())
            .await
            .unwrap();
        assert_eq!(w.calls.0.load(Ordering::SeqCst), 1);
        assert_eq!(configured.header().fingerprint, w.header.fingerprint);
        assert!(Arc::ptr_eq(configured.environments(), &w.environments));
        let _ = configured.identities();
        assert!(!w.marker.exists());
        let mut foreign = (*w.header).clone();
        foreign.proposal = ProposalId::new("foreign-proposal").unwrap();
        assert!(
            configured
                .verify(Arc::new(foreign), node.clone(), w.launch.clone())
                .await
                .is_err()
        );
        assert_eq!(w.calls.0.load(Ordering::SeqCst), 1);
        let selected = w
            .header
            .factory
            .agents
            .values()
            .flat_map(|a| a.skills.iter())
            .next()
            .unwrap()
            .clone();
        let file = configured.resources().selection(&[selected]).unwrap()[0]
            .skill_file
            .clone();
        std::fs::write(file, b"tampered resource").unwrap();
        assert!(
            configured
                .verify(w.header.clone(), node, w.launch.clone())
                .await
                .is_err()
        );
        assert!(!w.marker.exists());
    }
    #[tokio::test]
    async fn resource_context_cannot_substitute_an_empty_or_other_workflow_selection() {
        let w = world();
        let resources = materialize(
            w.root.path(),
            Default::default(),
            PathHost::Unix,
            MaterializationLimits::default(),
        )
        .await
        .unwrap();
        assert!(
            ConfiguredPreparation::new(
                w.header.clone(),
                resources,
                w.environments.clone(),
                identities(&w)
            )
            .await
            .is_err()
        );
        assert_eq!(w.calls.0.load(Ordering::SeqCst), 0);
        assert!(!w.marker.exists());
    }
}
#[cfg(not(unix))]
#[test]
fn unsupported_builtin_identity_host_requires_an_explicit_conformant_provider() {
    assert!(
        agentic_delivery_manager::adapters::host::DirectoryWitness::capture(&std::env::temp_dir())
            .is_err()
    );
}
