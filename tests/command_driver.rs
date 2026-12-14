#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "support/live_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{command::resolve_executable, ledger::OperationStage},
    model::*,
    runner::{Options, fakes::FakeContexts, ports::*, records::*},
};
use fixture::Live;
use std::{path::Path, sync::atomic::Ordering, time::Duration};
fn graph(argv: Vec<String>) -> (Workflow, FakeContexts) {
    (
        Workflow {
            id: "literal-command".into(),
            entry: "command".into(),
            nodes: vec![
                Node::Command {
                    id: "command".into(),
                    context: Context::Proposal,
                    argv,
                },
                Node::Terminal {
                    id: "zero".into(),
                    label: "Zero".into(),
                    result: TerminalResult::Succeeded,
                },
                Node::Terminal {
                    id: "nonzero".into(),
                    label: "Nonzero".into(),
                    result: TerminalResult::Failed,
                },
                Node::Terminal {
                    id: "launch".into(),
                    label: "Launch failure".into(),
                    result: TerminalResult::Failed,
                },
            ],
            routes: [
                ("exited_zero", "zero"),
                ("exited_nonzero", "nonzero"),
                ("launch_error", "launch"),
            ]
            .into_iter()
            .map(|(outcome, target)| Route {
                source: "command".into(),
                outcome: outcome.into(),
                target: target.into(),
                max_traversals: Some(1),
                limit_scope: Some(Context::Proposal),
                on_limit: None,
            })
            .collect(),
            max_runtime_seconds: None,
            count_human_wait: false,
            on_runtime_limit: None,
            triggers: vec![],
            backlog: None,
        },
        FakeContexts::default(),
    )
}
async fn ready(t: &mut Live) {
    t.wait(|status| {
        status.ready
            && status
                .view
                .state
                .visits
                .values()
                .any(|visit| visit.node == "command" && visit.started)
    })
    .await;
}
async fn file(path: &Path) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn literal_argv_explicit_environment_cwd_and_argv_zero_survive_without_shell_expansion() {
    let values = [
        "a b",
        "*",
        "; touch forbidden",
        "$(touch forbidden)",
        "quote\" and \\ slash",
        "é字",
    ];
    let mut t = Live::new(|cwd, binary| {
        let mut argv = vec![
            binary.file_name().unwrap().to_str().unwrap().into(),
            "--command".into(),
            "echo".into(),
            cwd.join("audit.json").to_str().unwrap().into(),
        ];
        argv.extend(values.iter().map(|value| value.to_string()));
        graph(argv)
    })
    .await;
    t.completed().await;
    let audit: serde_json::Value =
        serde_json::from_slice(&std::fs::read(t.cwd.join("audit.json")).unwrap()).unwrap();
    assert_eq!(audit["arguments"], serde_json::json!(values));
    assert_eq!(audit["cwd"], t.cwd.to_str().unwrap());
    assert_eq!(audit["value"], "explicit value ; $not-expanded");
    assert_eq!(audit["ambientHome"], false);
    assert_eq!(
        audit["argv0"],
        fixture::protocol::binary()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert!(!t.cwd.join("forbidden").exists());
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.close(true).await;
}
#[tokio::test]
async fn only_an_explicit_shell_interprets_a_script() {
    let mut t = Live::new(|_, _| {
        graph(vec![
            "/bin/sh".into(),
            "-c".into(),
            "printf shell > shell-marker".into(),
        ])
    })
    .await;
    t.completed().await;
    assert_eq!(std::fs::read(t.cwd.join("shell-marker")).unwrap(), b"shell");
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.close(true).await;
}
#[tokio::test]
async fn actual_numeric_and_unsolicited_signal_exits_keep_mechanical_causes() {
    for (mode, value, expected) in [
        ("exit", "0", Completion::Command { exit: Some(0) }),
        ("exit", "7", Completion::Command { exit: Some(7) }),
        (
            "signal",
            "15",
            Completion::CommandSignaled {
                signal: 15.try_into().unwrap(),
                core_dumped: false,
            },
        ),
    ] {
        let mut t = Live::new(|_, binary| {
            graph(vec![
                binary.to_str().unwrap().into(),
                "--command".into(),
                mode.into(),
                value.into(),
            ])
        })
        .await;
        let status = t.completed().await;
        let records = t.journal.snapshot().await.unwrap();
        let record = records.operations.values().next().unwrap();
        assert!(
            matches!(&record.stage,OperationStage::Completed{completion,..}if completion==&expected)
        );
        assert_eq!(status.view.state.counters.len(), 1);
        assert_eq!(status.view.state.counters[0].count, 1);
        let duplicate = t
            .handle
            .observe(Observation {
                key: record.binding.key().clone(),
                visit: record.binding.visit().clone(),
                epoch: record.binding.epoch(),
                completion: expected.clone(),
            })
            .await
            .unwrap();
        assert!(duplicate.duplicate);
        assert_eq!(
            t.handle.status().view.state.counters,
            status.view.state.counters
        );
        assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
        t.close(true).await;
    }
}
#[tokio::test]
async fn definitive_exec_failure_is_one_launch_error_not_a_shell_fallback_or_retry() {
    let mut t = Live::new(|cwd, _| {
        use std::os::unix::fs::PermissionsExt;
        let executable = cwd.join("not-an-executable-format");
        std::fs::write(&executable, b"printf forbidden > accidental-shell\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        graph(vec![executable.to_str().unwrap().into()])
    })
    .await;
    t.completed().await;
    let snapshot = t.journal.snapshot().await.unwrap();
    assert_eq!(snapshot.operations.len(), 1);
    assert!(matches!(
        snapshot.operations.values().next().unwrap().stage,
        OperationStage::Completed {
            completion: Completion::Command { exit: None },
            ..
        }
    ));
    assert!(!t.cwd.join("accidental-shell").exists());
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    assert!(t.scope.launches.lock().unwrap().is_empty());
    t.restart(true).await;
    t.completed().await;
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.close(true).await;
}
#[tokio::test]
async fn output_flood_is_bounded_and_administrative_stop_is_not_an_exit_outcome_or_retry() {
    let mut t = Live::with_options(
        |cwd, binary| {
            graph(vec![
                binary.to_str().unwrap().into(),
                "--command".into(),
                "flood-hold".into(),
                cwd.join("ready").to_str().unwrap().into(),
            ])
        },
        Options::default(),
        256,
    )
    .await;
    file(&t.cwd.join("ready")).await;
    ready(&mut t).await;
    let record = t
        .journal
        .snapshot()
        .await
        .unwrap()
        .operations
        .values()
        .next()
        .unwrap()
        .clone();
    let output = t.command.output(record.binding.key()).unwrap();
    assert_eq!(output.stdout.len(), 256);
    assert_eq!(output.stderr.len(), 256);
    assert!(!format!("{output:?}").contains("eeee"));
    t.handle.control(Control::Pause).await.unwrap();
    let stopped = t.journal.snapshot().await.unwrap();
    assert!(matches!(
        stopped.operations.values().next().unwrap().stage,
        OperationStage::Quiescent { continuable: false }
    ));
    assert!(
        t.handle
            .status()
            .view
            .state
            .visits
            .values()
            .all(|visit| visit.completion.is_none())
    );
    for _ in 0..3 {
        let _ = t.handle.control(Control::Resume).await;
        t.wait(|status| matches!(status.view.state.phase, Phase::ReconciliationRequired))
            .await;
        assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    }
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    // Shutdown does not erase the unresolved failed-resume diagnosis. Native
    // cleanup still runs; the original invocation remains nonresumable.
    t.close(false).await;
}
#[tokio::test]
async fn missing_scope_proof_blocks_pause_even_after_the_native_child_is_stopped() {
    let mut t = Live::new(|cwd, binary| {
        graph(vec![
            binary.to_str().unwrap().into(),
            "--command".into(),
            "hold".into(),
            cwd.join("ready").to_str().unwrap().into(),
        ])
    })
    .await;
    file(&t.cwd.join("ready")).await;
    ready(&mut t).await;
    t.scope.uncertain.store(true, Ordering::SeqCst);
    assert!(t.handle.control(Control::Pause).await.is_err());
    assert!(matches!(
        t.handle.status().view.state.phase,
        Phase::ReconciliationRequired
    ));
    assert!(
        t.handle
            .status()
            .view
            .state
            .visits
            .values()
            .all(|visit| visit.completion.is_none())
    );
    t.scope.uncertain.store(false, Ordering::SeqCst);
    t.handle.control(Control::Reconcile).await.unwrap();
    t.wait(|status| status.ready && matches!(status.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.close(true).await;
}
#[tokio::test]
async fn stop_exit_races_never_invent_an_administrative_nonzero_route() {
    for _ in 0..4 {
        let t = Live::new(|cwd, binary| {
            graph(vec![
                binary.to_str().unwrap().into(),
                "--command".into(),
                "echo".into(),
                cwd.join("ready").to_str().unwrap().into(),
            ])
        })
        .await;
        file(&t.cwd.join("ready")).await;
        let _ = t.handle.control(Control::Pause).await.unwrap();
        let record = t
            .journal
            .snapshot()
            .await
            .unwrap()
            .operations
            .values()
            .next()
            .unwrap()
            .clone();
        match record.stage {
            OperationStage::Completed { completion, .. } => {
                assert_eq!(completion, Completion::Command { exit: Some(0) })
            }
            OperationStage::Quiescent { continuable: false } => assert!(
                t.handle
                    .status()
                    .view
                    .state
                    .visits
                    .values()
                    .all(|visit| visit.completion.is_none())
            ),
            stage => panic!("unresolved stop/exit race: {stage:?}"),
        }
        assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
        t.close(true).await;
    }
}
#[tokio::test]
async fn a_replaced_controller_attaches_to_the_original_command_and_cannot_invoke_it_again() {
    let mut t = Live::new(|cwd, binary| {
        graph(vec![
            binary.to_str().unwrap().into(),
            "--command".into(),
            "hold".into(),
            cwd.join("ready").to_str().unwrap().into(),
        ])
    })
    .await;
    file(&t.cwd.join("ready")).await;
    ready(&mut t).await;
    let before = t
        .journal
        .snapshot()
        .await
        .unwrap()
        .operations
        .values()
        .next()
        .unwrap()
        .clone();
    let old = ExecutionControl {
        key: before.binding.key().clone(),
        epoch: before.binding.epoch(),
    };
    t.restart(true).await;
    t.wait(|status| status.ready && matches!(status.view.state.phase, Phase::Running))
        .await;
    assert!(t.command.suspend(old).await.is_err());
    let after = t
        .journal
        .snapshot()
        .await
        .unwrap()
        .operations
        .values()
        .next()
        .unwrap()
        .clone();
    assert!(before.binding.same_payload(&after.binding));
    assert_eq!(before.native, after.native);
    assert_eq!(after.binding.epoch(), 2);
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.handle.control(Control::Pause).await.unwrap();
    t.close(true).await;
}
#[tokio::test]
async fn explicit_relative_and_empty_path_entries_preserve_cwd_resolution_and_shadowing() {
    use agentic_delivery_manager::adapters::{
        contracts::*,
        host::{DirectoryWitness, capture_executable},
    };
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("cwd");
    let absolute = root.path().join("absolute");
    std::fs::create_dir_all(cwd.join("nested")).unwrap();
    std::fs::create_dir(&absolute).unwrap();
    let program = "literal-path-probe";
    for directory in [&cwd, &cwd.join("nested"), &absolute] {
        std::fs::copy(fixture::protocol::binary(), directory.join(program)).unwrap();
    }
    let mut launch = LaunchBinding {
        version: 1,
        project: "resolution-only".into(),
        environment: "resolution-only".into(),
        factory_fingerprint: Sha256Digest::bytes(b"read-only PATH regression"),
        directory: DirectoryWitness::capture(&cwd).unwrap().binding().clone(),
        adapter: "command".into(),
        profile: "literal-argv-v1".into(),
        executable: capture_executable(
            &absolute.join(program),
            "operator-approved",
            128 * 1024 * 1024,
        )
        .unwrap(),
        model: None,
        tools: Default::default(),
        authority: "explicit-resolution-policy".into(),
        scope_profile: "resolution-only".into(),
        credential_reference: None,
        environment_reference: "explicit-PATH".into(),
    };
    // Only resolve/read identities: no scope, process, shell or host cwd change.
    for prefix in [".", "nested", ""] {
        let path = format!("{prefix}:{}", absolute.display());
        launch.executable = capture_executable(
            &absolute.join(program),
            "operator-approved",
            128 * 1024 * 1024,
        )
        .unwrap();
        assert!(
            resolve_executable(
                launch.clone(),
                program.into(),
                [("PATH".into(), path.clone())].into()
            )
            .await
            .is_err(),
            "later approved file must not bypass {prefix:?}"
        );
        let selected = if prefix == "nested" {
            cwd.join("nested").join(program)
        } else {
            cwd.join(program)
        };
        launch.executable =
            capture_executable(&selected, "operator-approved", 128 * 1024 * 1024).unwrap();
        assert!(
            resolve_executable(
                launch.clone(),
                program.into(),
                [("PATH".into(), path)].into()
            )
            .await
            .is_ok(),
            "explicit {prefix:?} resolves from the bound cwd"
        );
        assert!(
            resolve_executable(
                launch.clone(),
                program.into(),
                [("PATH".into(), format!("{}:{prefix}", absolute.display()))].into()
            )
            .await
            .is_err(),
            "relative entry must not jump ahead of an earlier absolute candidate"
        );
        // PATH with only the explicit relative/empty entry works too.
        assert!(
            resolve_executable(
                launch.clone(),
                program.into(),
                [("PATH".into(), prefix.into())].into()
            )
            .await
            .is_ok()
        );
    }
}
#[tokio::test]
async fn explicit_path_resolution_rejects_ambient_and_shadowed_programs_before_spawn() {
    let mut t = Live::new(|cwd, binary| {
        graph(vec![
            binary.to_str().unwrap().into(),
            "--command".into(),
            "hold".into(),
            cwd.join("ready").to_str().unwrap().into(),
        ])
    })
    .await;
    file(&t.cwd.join("ready")).await;
    ready(&mut t).await;
    let record = t
        .journal
        .snapshot()
        .await
        .unwrap()
        .operations
        .values()
        .next()
        .unwrap()
        .clone();
    let basename = fixture::protocol::binary()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        resolve_executable(record.launch.clone(), basename.clone(), Default::default())
            .await
            .is_err()
    );
    let shadow = t.root.path().join("shadow");
    std::fs::create_dir(&shadow).unwrap();
    let path = shadow.join(&basename);
    std::fs::copy(fixture::protocol::binary(), &path).unwrap();
    let value = std::env::join_paths([
        shadow.as_path(),
        fixture::protocol::binary().parent().unwrap(),
    ])
    .unwrap()
    .into_string()
    .unwrap();
    assert!(
        resolve_executable(record.launch, basename, [("PATH".into(), value)].into())
            .await
            .is_err()
    );
    assert_eq!(t.scope.attempts.load(Ordering::SeqCst), 1);
    t.handle.control(Control::Pause).await.unwrap();
    t.close(true).await;
}
