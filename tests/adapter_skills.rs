use agentic_delivery_manager::{adapters::skills::*, model::Skill};
use std::{collections::BTreeMap, sync::Arc};
fn skill(extra: impl IntoIterator<Item = (String, Vec<u8>)>) -> BTreeMap<String, Arc<Skill>> {
    let mut files = BTreeMap::from([(
        "SKILL.md".into(),
        b"---\nname: frozen\ndescription: Frozen\n---\nCaptured instructions\n".to_vec(),
    )]);
    files.extend(extra);
    [(
        "frozen".into(),
        Arc::new(Skill {
            name: "frozen".into(),
            description: "Frozen".into(),
            instructions: "Captured instructions".into(),
            metadata: serde_json::json!({"allowed-tools":["bash"]}),
            source: "deleted-source/SKILL.md".into(),
            files,
        }),
    )]
    .into()
}
#[test]
fn host_paths_are_strict_and_never_normalize_literal_unix_backslashes_into_nested_paths() {
    let limits = MaterializationLimits::default();
    assert_eq!(
        resource_path("a\\b.py", PathHost::Unix, &limits).unwrap(),
        vec!["a\\b.py"]
    );
    assert_eq!(
        resource_path("a/b.py", PathHost::Unix, &limits).unwrap(),
        vec!["a", "b.py"]
    );
    for path in [
        "../escape",
        "a/../escape",
        "/absolute",
        "a//b",
        "./a",
        "a/./b",
        "a/",
        "a\0b",
    ] {
        assert!(
            resource_path(path, PathHost::Unix, &limits).is_err(),
            "{path:?}"
        );
    }
    for path in [
        "a\\b.py",
        "C:drive",
        "CON",
        "aux.txt",
        "NUL",
        "COM1.log",
        "LPT9",
        "a:stream",
        "trailing.",
        "space ",
        "a?b",
    ] {
        assert!(
            resource_path(path, PathHost::Windows, &limits).is_err(),
            "{path:?}"
        );
    }
    assert!(resource_path("references/check.txt", PathHost::Windows, &limits).is_ok());
}
#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
        path::Path,
    };
    // The API takes an existing 0700 run directory, not an arbitrary state root.
    // TempDir follows the caller's umask; make that fixture boundary explicit.
    mod tempfile {
        pub fn tempdir() -> std::io::Result<::tempfile::TempDir> {
            use std::os::unix::fs::PermissionsExt;
            let dir = ::tempfile::tempdir()?;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
            Ok(dir)
        }
    }
    async fn prepare(root: &Path, skills: BTreeMap<String, Arc<Skill>>) -> MaterializedSkills {
        materialize(
            root,
            skills,
            PathHost::Unix,
            MaterializationLimits::default(),
        )
        .await
        .unwrap()
    }
    fn bundle(materialized: &MaterializedSkills) -> std::path::PathBuf {
        materialized.selection(&["frozen".into()]).unwrap()[0]
            .skill_file
            .parent()
            .unwrap()
            .to_owned()
    }
    #[tokio::test]
    async fn empty_selection_stays_empty_and_exact_verified_reuse_does_not_recreate_resources() {
        let root = tempfile::tempdir().unwrap();
        let prepared = prepare(root.path(), BTreeMap::new()).await;
        assert!(prepared.selection(&[]).unwrap().is_empty());
        assert!(prepared.selection(&["ambient".into()]).is_err());
        assert_eq!(fs::read_dir(prepared.directory()).unwrap().count(), 1);
        let inode = fs::metadata(prepared.directory()).unwrap().ino();
        prepared.verify().await.unwrap();
        let reopened = prepare(root.path(), BTreeMap::new()).await;
        assert_eq!(inode, fs::metadata(reopened.directory()).unwrap().ino());
        assert_eq!(prepared.selection_digest(), reopened.selection_digest());
    }
    #[tokio::test]
    async fn only_frozen_bytes_are_used_after_sources_change_or_disappear_and_scripts_never_run() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let marker = root.path().join("SCRIPT-MUST-NOT-RUN");
        let script = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
        let script_path = source.path().join("script.sh");
        fs::write(&script_path, &script).unwrap();
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
        let files = skill([
            ("scripts/setup.sh".into(), fs::read(&script_path).unwrap()),
            ("binary.dat".into(), vec![0, 255, 128, b'\n']),
        ]);
        fs::write(&script_path, "ALTERED ORIGINAL").unwrap();
        source.close().unwrap();
        let prepared = prepare(root.path(), files.clone()).await;
        let directory = bundle(&prepared);
        assert_eq!(
            fs::read(directory.join("scripts/setup.sh")).unwrap(),
            script.as_bytes()
        );
        assert_eq!(
            fs::read(directory.join("binary.dat")).unwrap(),
            vec![0, 255, 128, b'\n']
        );
        assert!(!marker.exists());
        for path in [
            directory.join("SKILL.md"),
            directory.join("scripts/setup.sh"),
            directory.join("binary.dat"),
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            fs::metadata(prepared.directory())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        prepared.verify().await.unwrap();
        let reopened = prepare(root.path(), files).await;
        reopened.verify().await.unwrap();
        assert!(!marker.exists());
    }
    #[tokio::test]
    async fn nested_and_literal_backslash_resources_remain_distinct_native_files() {
        let root = tempfile::tempdir().unwrap();
        let prepared = prepare(
            root.path(),
            skill([
                ("a/b.py".into(), b"nested".to_vec()),
                ("a\\b.py".into(), b"literal".to_vec()),
            ]),
        )
        .await;
        let directory = bundle(&prepared);
        assert_eq!(fs::read(directory.join("a/b.py")).unwrap(), b"nested");
        assert_eq!(fs::read(directory.join("a\\b.py")).unwrap(), b"literal");
        prepared.verify().await.unwrap();
    }
    #[tokio::test]
    async fn invalid_paths_file_directory_collisions_and_excessive_storage_fail_before_output_creation()
     {
        for path in [
            "../escape",
            "a/../escape",
            "/absolute",
            "a//b",
            "./a",
            "a/./b",
            "a/",
            "a\0b",
        ] {
            let root = tempfile::tempdir().unwrap();
            assert!(
                materialize(
                    root.path(),
                    skill([(path.into(), vec![1])]),
                    PathHost::Unix,
                    MaterializationLimits::default()
                )
                .await
                .is_err()
            );
            assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        }
        let root = tempfile::tempdir().unwrap();
        assert!(
            materialize(
                root.path(),
                skill([("a".into(), vec![1]), ("a/b".into(), vec![2])]),
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        for limits in [
            MaterializationLimits {
                bytes: 1,
                ..MaterializationLimits::default()
            },
            MaterializationLimits {
                files: 1,
                ..MaterializationLimits::default()
            },
            MaterializationLimits {
                bundles: 0,
                ..MaterializationLimits::default()
            },
            MaterializationLimits {
                depth: 129,
                ..MaterializationLimits::default()
            },
            MaterializationLimits {
                manifest_bytes: 1,
                ..MaterializationLimits::default()
            },
        ] {
            let root = tempfile::tempdir().unwrap();
            assert!(
                materialize(
                    root.path(),
                    skill([("extra".into(), vec![1])]),
                    PathHost::Unix,
                    limits
                )
                .await
                .is_err()
            );
            assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        }
    }
    #[tokio::test]
    async fn directory_and_path_metadata_expansion_is_charged_even_for_empty_file_bytes() {
        for limits in [
            MaterializationLimits {
                entries: 4,
                ..MaterializationLimits::default()
            },
            MaterializationLimits {
                metadata_bytes: 64,
                ..MaterializationLimits::default()
            },
        ] {
            let root = tempfile::tempdir().unwrap();
            let error = match materialize(
                root.path(),
                skill([("one/two/three/four/five/data".into(), vec![])]),
                PathHost::Unix,
                limits,
            )
            .await
            {
                Ok(_) => panic!("directories and path metadata consume storage"),
                Err(error) => error,
            };
            assert!(error.contains("entry/path-metadata"));
            assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        }
    }

    #[tokio::test]
    async fn file_and_directory_symlink_replacement_never_escape_or_reuse_matching_outside_bytes() {
        for replacement in ["file", "directory", "bundle", "resource-root"] {
            let root = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            let files = skill([("references/check".into(), b"captured".to_vec())]);
            let prepared = prepare(root.path(), files.clone()).await;
            let directory = bundle(&prepared);
            let original = fs::read(directory.join("SKILL.md")).unwrap();
            fs::write(outside.path().join("SKILL.md"), &original).unwrap();
            fs::create_dir(outside.path().join("references")).unwrap();
            fs::set_permissions(
                outside.path().join("references"),
                fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            fs::write(outside.path().join("references/check"), b"captured").unwrap();
            for path in [
                outside.path().join("SKILL.md"),
                outside.path().join("references/check"),
            ] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
            }
            match replacement {
                "file" => {
                    fs::remove_file(directory.join("SKILL.md")).unwrap();
                    symlink(outside.path().join("SKILL.md"), directory.join("SKILL.md")).unwrap();
                }
                "directory" => {
                    fs::remove_dir_all(directory.join("references")).unwrap();
                    symlink(
                        outside.path().join("references"),
                        directory.join("references"),
                    )
                    .unwrap();
                }
                "bundle" => {
                    fs::remove_dir_all(&directory).unwrap();
                    symlink(outside.path(), &directory).unwrap();
                }
                _ => {
                    let moved = root.path().join("saved-owned-resources");
                    fs::rename(prepared.directory(), &moved).unwrap();
                    symlink(&moved, prepared.directory()).unwrap();
                }
            }
            assert!(prepared.verify().await.is_err(), "{replacement}");
            assert!(
                materialize(
                    root.path(),
                    files,
                    PathHost::Unix,
                    MaterializationLimits::default()
                )
                .await
                .is_err(),
                "{replacement}"
            );
            assert_eq!(fs::read(outside.path().join("SKILL.md")).unwrap(), original);
            assert_eq!(
                fs::read(outside.path().join("references/check")).unwrap(),
                b"captured"
            );
        }
    }
    #[tokio::test]
    async fn changed_truncated_executable_hardlinked_or_extra_resource_evidence_is_not_repaired() {
        for mode in [
            "changed",
            "truncated",
            "executable",
            "hardlink",
            "extra",
            "manifest",
        ] {
            let root = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            let files = skill([]);
            let prepared = prepare(root.path(), files.clone()).await;
            let target = bundle(&prepared).join("SKILL.md");
            match mode {
                "changed" => fs::write(&target, b"changed").unwrap(),
                "truncated" => fs::write(&target, b"").unwrap(),
                "executable" => {
                    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap()
                }
                "hardlink" => {
                    fs::hard_link(&target, outside.path().join("alias")).unwrap();
                }
                "extra" => fs::write(bundle(&prepared).join("unselected.md"), b"extra").unwrap(),
                _ => fs::write(
                    prepared.directory().join("manifest.json"),
                    b"{\"version\":1,\"version\":1}",
                )
                .unwrap(),
            }
            assert!(prepared.verify().await.is_err(), "{mode}");
            assert!(
                materialize(
                    root.path(),
                    files,
                    PathHost::Unix,
                    MaterializationLimits::default()
                )
                .await
                .is_err(),
                "{mode}"
            );
        }
    }
    #[tokio::test]
    async fn root_symlinks_replaced_anchors_and_incomplete_directories_are_refused() {
        let parent = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let alias = parent.path().join("alias");
        symlink(outside.path(), &alias).unwrap();
        assert!(
            materialize(
                &alias,
                skill([]),
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert!(!outside.path().join(RESOURCE_DIRECTORY).exists());
        let root = tempfile::tempdir().unwrap();
        let prepared = prepare(root.path(), skill([])).await;
        let moved = root.path().join("old-resources");
        fs::rename(prepared.directory(), &moved).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(prepared.directory())
            .unwrap();
        assert!(prepared.verify().await.is_err());
        assert!(
            materialize(
                root.path(),
                skill([]),
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert_eq!(fs::read_dir(prepared.directory()).unwrap().count(), 0);
    }
    #[tokio::test]
    async fn nonprivate_non_utf8_or_changed_selection_roots_fail_without_rewriting_evidence() {
        use std::os::unix::ffi::OsStringExt;
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            materialize(
                root.path(),
                skill([]),
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        let parent = tempfile::tempdir().unwrap();
        let invalid = parent.path().join(std::ffi::OsString::from_vec(vec![0xff]));
        fs::create_dir(&invalid).unwrap();
        fs::set_permissions(&invalid, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            materialize(
                &invalid,
                skill([]),
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert!(!invalid.join(RESOURCE_DIRECTORY).exists());
        let root = tempfile::tempdir().unwrap();
        let original = skill([]);
        let prepared = prepare(root.path(), original.clone()).await;
        let original_bytes = fs::read(bundle(&prepared).join("SKILL.md")).unwrap();
        let mut changed = original;
        Arc::make_mut(changed.get_mut("frozen").unwrap())
            .files
            .get_mut("SKILL.md")
            .unwrap()
            .extend_from_slice(b"NEW SELECTION");
        assert!(
            materialize(
                root.path(),
                changed,
                PathHost::Unix,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
        assert_eq!(
            fs::read(bundle(&prepared).join("SKILL.md")).unwrap(),
            original_bytes
        );
        prepared.verify().await.unwrap();
    }

    #[tokio::test]
    async fn frozen_workflow_materializes_only_referenced_agents_selected_bundles() {
        use agentic_delivery_manager::{load_factory, runner::records::*};
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        let unused = Skill {
            name: "unselected".into(),
            description: "Unused".into(),
            instructions: "Unused".into(),
            metadata: serde_json::json!({}),
            source: "unselected/SKILL.md".into(),
            files: [("SKILL.md".into(), b"UNSELECTED-BYTES".to_vec())].into(),
        };
        factory.skills.insert(unused.name.clone(), unused);
        let header = FrozenRun::new(
            factory,
            "proposal-delivery",
            RunId::new("run").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let prepared = materialize_workflow(root.path(), &header, MaterializationLimits::default())
            .await
            .unwrap();
        assert!(prepared.selection(&["unselected".into()]).is_err());
        let selected: std::collections::BTreeSet<_> = header
            .graph()
            .nodes
            .iter()
            .filter_map(|node| {
                if let agentic_delivery_manager::model::Node::Agent { agent, .. } = node {
                    Some(&header.factory.agents[agent])
                } else {
                    None
                }
            })
            .flat_map(|agent| agent.skills.iter().cloned())
            .collect();
        assert_eq!(
            fs::read_dir(prepared.directory()).unwrap().count(),
            selected.len() + 1
        );
        prepared
            .selection(&selected.into_iter().collect::<Vec<_>>())
            .unwrap();
        prepared.verify().await.unwrap();
    }
    #[tokio::test]
    async fn nonnative_unrepresentable_host_paths_fail_explicitly_instead_of_becoming_aliases() {
        let root = tempfile::tempdir().unwrap();
        let error = match materialize(
            root.path(),
            skill([("a\\b.py".into(), vec![1])]),
            PathHost::Windows,
            MaterializationLimits::default(),
        )
        .await
        {
            Ok(_) => panic!("literal backslash is not a Windows filename"),
            Err(error) => error,
        };
        assert!(error.contains("unrepresentable"));
        assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
        assert!(
            materialize(
                root.path(),
                skill([]),
                PathHost::Windows,
                MaterializationLimits::default()
            )
            .await
            .is_err()
        );
    }
}
#[cfg(not(unix))]
#[tokio::test]
async fn unsupported_no_follow_backend_fails_before_creating_resources() {
    let root = tempfile::tempdir().unwrap();
    assert!(
        materialize(
            root.path(),
            skill([]),
            PathHost::native(),
            MaterializationLimits::default()
        )
        .await
        .is_err()
    );
    assert!(!root.path().join(RESOURCE_DIRECTORY).exists());
}
