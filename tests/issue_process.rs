use agentic_delivery_manager::issues::{
    TrackerConnection,
    process::{fake::*, *},
};
use cap_std::{ambient_authority, fs::Dir};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
fn id(sequence: u16) -> NativeCallId {
    NativeCallId::Workflow {
        run: "run".into(),
        visit: "visit-2".into(),
        operation: "operation-3".into(),
        sequence,
    }
}
fn config(root: &str) -> TrackerConnection {
    TrackerConnection::Beads {
        root: root.into(),
        executable: Some("tools/bd custom".into()),
    }
}
fn port(
    root: &std::path::Path,
    scope: Option<Arc<dyn ProcessScope>>,
    limits: ProcessLimits,
) -> Arc<NativeProcessPort> {
    Arc::new(
        NativeProcessPort::new(
            &config("tracker"),
            Dir::open_ambient_dir(root, ambient_authority()).unwrap(),
            NativeEnvironment::new(BTreeMap::from([("PATH".into(), "explicit-bin".into())]))
                .unwrap(),
            scope,
            limits,
        )
        .unwrap(),
    )
}
fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("tracker")).unwrap();
    std::fs::write(root.path().join("tracker/marker"), b"selected-project").unwrap();
    root
}
#[tokio::test]
async fn native_launch_requires_a_tracked_descendant_scope_and_never_has_an_uncontained_fallback() {
    let root = fixture();
    let args = NativeArgs::new().flag("--version").unwrap();
    assert_eq!(
        port(root.path(), None, ProcessLimits::default())
            .execute(id(0), args.clone())
            .await
            .err()
            .unwrap(),
        ProcessError::not_started(ProcessErrorKind::ScopeRequired)
    );
    let scope = Arc::new(FakeProcessScope::new(Containment::Unavailable, true));
    let error = port(root.path(), Some(scope.clone()), ProcessLimits::default())
        .execute(id(0), args)
        .await
        .err()
        .unwrap();
    assert_eq!(error.effect, ProcessEffect::NotStarted);
    assert!(scope.calls().is_empty());
}
#[tokio::test]
async fn argv_cwd_closed_stdin_and_minimal_environment_are_explicit_and_user_text_never_adds_arguments()
 {
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    scope.push(Script::output("created"));
    let port = port(root.path(), Some(scope.clone()), ProcessLimits::default());
    let title = "--json; $(touch outside) `command` \"quoted\"\n✓";
    let args = NativeArgs::new()
        .word("create")
        .unwrap()
        .option_value("--title", title)
        .unwrap()
        .flag("--json")
        .unwrap();
    let output = port.execute(id(0), args).await.unwrap();
    assert_eq!(output.stdout(), b"created");
    let calls = scope.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, "tools/bd custom");
    assert_eq!(
        calls[0].args,
        vec![
            "create".to_owned(),
            format!("--title={title}"),
            "--json".to_owned()
        ]
    );
    assert!(calls[0].stdin_closed);
    assert!(!calls[0].inherit_environment);
    assert_eq!(calls[0].environment.len(), 4);
    assert_eq!(calls[0].environment["PATH"], "explicit-bin");
    assert_eq!(calls[0].environment["TERM"], "dumb");
    assert_eq!(
        calls[0].directory.read("marker").unwrap(),
        b"selected-project"
    );
    assert!(NativeArgs::new().positional("--different-command").is_err());
    assert!(NativeArgs::new().word("sh -c").is_err());
    assert!(
        NativeArgs::new()
            .option_value("--title;command", "text")
            .is_err()
    );
    assert!(
        NativeArgs::new()
            .option_value("--title", "bad\0input")
            .is_err()
    );
    let terminal = NativeArgs::new()
        .word("comments")
        .unwrap()
        .word("add")
        .unwrap()
        .positional("bd-one")
        .unwrap()
        .end_value("--body; literal")
        .unwrap()
        .flag("--json")
        .unwrap()
        .option_value("--type", "related")
        .unwrap();
    assert_eq!(
        terminal.values(),
        [
            "comments",
            "add",
            "bd-one",
            "--json",
            "--type=related",
            "--",
            "--body; literal"
        ]
    );
    assert!(terminal.clone().word("another-command").is_err());
    assert!(terminal.clone().positional("extra-data").is_err());
    assert!(terminal.end_value("second").is_err());
    for key in [
        "BD_AUTO_START",
        "BACKLOG_AUTO_COMMIT",
        "GITHUB_TOKEN",
        "RUST_LOG",
    ] {
        assert!(
            NativeEnvironment::new(BTreeMap::from([(key.into(), "not inherited".into())])).is_err()
        );
    }
}
#[tokio::test]
async fn executable_and_version_failures_are_typed_without_copying_tool_output_into_diagnostics() {
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let mut missing = Script::output("");
    missing.launch_error = Some(ProcessError::not_started(
        ProcessErrorKind::ExecutableMissing,
    ));
    scope.push(missing);
    scope.push(Script::output("unsupported-version credential-echo"));
    let port = port(root.path(), Some(scope.clone()), ProcessLimits::default());
    let error = port
        .execute(id(0), NativeArgs::new().flag("--version").unwrap())
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ProcessErrorKind::ExecutableMissing);
    assert_eq!(error.effect, ProcessEffect::NotStarted);
    let output = port
        .execute(id(1), NativeArgs::new().flag("--version").unwrap())
        .await
        .unwrap();
    let error = output.require_version("bd version 1.4.0").unwrap_err();
    assert_eq!(error.kind, ProcessErrorKind::UnsupportedVersion);
    assert!(!error.to_string().contains("credential-echo"));
    assert_eq!(scope.calls().len(), 2);
}
#[tokio::test]
async fn stdout_stderr_and_argument_bounds_are_finite_and_stream_failures_cannot_claim_nonexecution()
 {
    for stderr in [false, true] {
        let root = fixture();
        let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
        let mut script = Script::output("");
        if stderr {
            script.stderr = vec![PipeEvent::Bytes(vec![1; 9])]
        } else {
            script.stdout = vec![PipeEvent::Bytes(vec![1; 5]), PipeEvent::Bytes(vec![2; 5])]
        };
        scope.push(script);
        let port = port(
            root.path(),
            Some(scope.clone()),
            ProcessLimits {
                stdout_bytes: 8,
                stderr_bytes: 8,
                ..Default::default()
            },
        );
        let error = port
            .execute(id(0), NativeArgs::new().word("list").unwrap())
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, ProcessErrorKind::OutputLimit);
        assert_eq!(error.effect, ProcessEffect::MayHaveStarted);
        assert_eq!(error.quiescence, ScopeState::Stopped);
        assert!(scope.cancelled(&id(0)));
    }
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let port = port(
        root.path(),
        Some(scope.clone()),
        ProcessLimits {
            argument_bytes: 8,
            ..Default::default()
        },
    );
    assert_eq!(
        port.execute(
            id(0),
            NativeArgs::new()
                .option_value("--title", "too-long")
                .unwrap()
        )
        .await
        .err()
        .unwrap()
        .effect,
        ProcessEffect::NotStarted
    );
    assert!(scope.calls().is_empty());
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let mut script = Script::output("");
    script.stdout = vec![PipeEvent::Error(ProcessError::not_started(
        ProcessErrorKind::Protocol,
    ))];
    scope.push(script);
    let port = crate::port(root.path(), Some(scope), ProcessLimits::default());
    assert_eq!(
        port.execute(id(0), NativeArgs::new().word("list").unwrap())
            .await
            .err()
            .unwrap()
            .effect,
        ProcessEffect::MayHaveStarted
    );
}
#[tokio::test]
async fn timeout_retains_unknown_jobs_and_capacity_until_the_scope_confirms_all_descendants_stopped()
 {
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(
        Containment::TrackedDescendants,
        false,
    ));
    let mut script = Script::output("");
    script.stdout = vec![PipeEvent::Pending];
    script.descendants_alive = true;
    scope.push(script);
    scope.push(Script::output("second"));
    let port = port(
        root.path(),
        Some(scope.clone()),
        ProcessLimits {
            workers: 1,
            deadline: Duration::from_millis(20),
            cancellation_grace: Duration::from_millis(10),
            ..Default::default()
        },
    );
    let error = port
        .execute(id(0), NativeArgs::new().word("create").unwrap())
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ProcessErrorKind::Deadline);
    assert_eq!(error.effect, ProcessEffect::MayHaveStarted);
    assert_eq!(error.quiescence, ScopeState::Unknown);
    assert!(scope.cancelled(&id(0)));
    let second = port
        .execute(id(1), NativeArgs::new().word("list").unwrap())
        .await
        .err()
        .unwrap();
    assert_eq!(second.effect, ProcessEffect::NotStarted);
    assert_eq!(scope.calls().len(), 1);
    scope.stopped(&id(0));
    assert_eq!(port.cancel(&id(0)).await.unwrap(), ScopeState::Stopped);
    assert_eq!(
        port.execute(id(1), NativeArgs::new().word("list").unwrap())
            .await
            .unwrap()
            .stdout(),
        b"second"
    );
}
#[tokio::test]
async fn dropping_a_launch_observer_requests_cancellation_and_never_authorizes_a_duplicate_or_late_launch()
 {
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let mut script = Script::output("");
    script.launch_pending = true;
    scope.push(script);
    let port = port(root.path(), Some(scope.clone()), ProcessLimits::default());
    let observer = port.clone();
    let task = tokio::spawn(async move {
        observer
            .execute(id(0), NativeArgs::new().word("create").unwrap())
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while scope.calls().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.err().unwrap().is_cancelled());
    assert!(scope.cancelled(&id(0)));
    assert_eq!(port.cancel(&id(0)).await.unwrap(), ScopeState::Stopped);
    let duplicate = port
        .execute(id(0), NativeArgs::new().word("create").unwrap())
        .await
        .err()
        .unwrap();
    assert_eq!(duplicate.effect, ProcessEffect::NotStarted);
    assert_eq!(scope.calls().len(), 1);
}
#[tokio::test]
async fn a_reaped_direct_child_does_not_prove_descendant_quiescence_or_confirm_a_tool_result() {
    let root = fixture();
    let scope = Arc::new(FakeProcessScope::new(
        Containment::TrackedDescendants,
        false,
    ));
    let mut script = Script::output("result from exited direct child");
    script.descendants_alive = true;
    scope.push(script);
    let port = port(root.path(), Some(scope.clone()), ProcessLimits::default());
    let error = port
        .execute(id(0), NativeArgs::new().word("create").unwrap())
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ProcessErrorKind::ScopeUnknown);
    assert_eq!(error.effect, ProcessEffect::MayHaveStarted);
    assert_eq!(error.quiescence, ScopeState::Unknown);
    assert_eq!(port.cancel(&id(999)).await.unwrap(), ScopeState::Unknown);
}
#[cfg(unix)]
#[tokio::test]
async fn native_working_directory_rejects_symlinks_and_missing_projects_without_discovery_or_initialization()
 {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("tracker")).unwrap();
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let port = port(root.path(), Some(scope.clone()), ProcessLimits::default());
    assert_eq!(
        port.execute(id(0), NativeArgs::new().word("list").unwrap())
            .await
            .err()
            .unwrap()
            .effect,
        ProcessEffect::NotStarted
    );
    assert!(scope.calls().is_empty());
}
