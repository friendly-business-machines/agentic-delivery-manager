use agentic_delivery_manager::{
    adapters::contracts::Sha256Digest,
    decisions::SignalNumber,
    model::{Context, Node, Route, SourcedWorkflow, Workflow},
    run_store::{CURRENT_STORE_VERSION, CommitFault, FailureInjector, RunStore},
    runner::{Options, Runner, fakes::*, ports::*, records::*},
};
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
#[path = "fixtures/run-store-v1/version_gate.rs"]
mod legacy_version_gate;
const V1: &[u8] = include_bytes!("fixtures/run-store-v1/run.sqlite3");
fn run() -> RunId {
    RunId::new("legacy").unwrap()
}
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(Sha256Digest::bytes(b"legacy").as_str());
    std::fs::create_dir(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(dir.join("run.sqlite3"), V1).unwrap();
    std::fs::write(dir.join("writer.lock"), []).unwrap();
    (root, dir)
}
fn raw_data(dir: &Path) -> BTreeMap<String, Vec<Vec<u8>>> {
    let db = Connection::open(dir.join("run.sqlite3")).unwrap();
    let mut snapshot = BTreeMap::new();
    for table in ["frozen", "state", "visits", "rounds", "questions"] {
        let mut q = db
            .prepare(&format!("SELECT data FROM {table} ORDER BY id"))
            .unwrap();
        snapshot.insert(
            table.into(),
            q.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect(),
        );
    }
    let mut q = db
        .prepare("SELECT printf('%d:%s',revision,kind) FROM events ORDER BY revision")
        .unwrap();
    snapshot.insert(
        "events".into(),
        q.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap().into_bytes())
            .collect(),
    );
    snapshot
}
fn version(dir: &Path) -> u32 {
    Connection::open(dir.join("run.sqlite3"))
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}
#[tokio::test]
async fn genuine_legacy_fixture_is_inspectable_without_migration_or_adapter_creation() {
    assert_eq!(
        Sha256Digest::bytes(V1).as_str(),
        "357ba5a65fefdad9a15fe8d46cfcb29ec478f0a9dca5549b81e613a2678ac6b0"
    );
    let (root, dir) = fixture();
    let before = raw_data(&dir);
    let view = RunStore::inspect(root.path(), &run()).await.unwrap();
    assert_eq!(view.store_version, 1);
    assert_eq!(view.header.format_version, 1);
    assert_eq!(view.state.runtime.consumed, Duration::from_secs(13));
    assert!(view.state.runtime.clock_paused);
    assert_eq!(view.state.questions.len(), 1);
    assert!(!view.state.sessions.is_empty());
    assert!(!view.state.counters.is_empty());
    assert!(view.state.rounds.values().any(|r| r.arrived.len() == 1));
    let history = RunStore::history(root.path(), &run(), view.state.revision, 0, 1000)
        .await
        .unwrap();
    for expected in [Some(0), Some(7), None] {
        assert!(
            history
                .visits
                .iter()
                .any(|v| v.completion == Some(Completion::Command { exit: expected }))
        );
    }
    assert!(
        RunStore::open(root.path(), &run(), "project", "environment")
            .await
            .err()
            .unwrap()
            .contains("explicit migration")
    );
    assert_eq!(version(&dir), 1);
    assert_eq!(before, raw_data(&dir));
    assert!(!dir.join("adapter.sqlite3").exists());
}
#[tokio::test]
async fn explicit_migration_preserves_all_legacy_bytes_and_is_idempotent_without_dispatch() {
    let (root, dir) = fixture();
    let before = raw_data(&dir);
    let old = RunStore::inspect(root.path(), &run()).await.unwrap();
    let migrated = RunStore::migrate(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    assert_eq!(migrated.store_version, CURRENT_STORE_VERSION);
    assert_eq!(migrated.header, old.header);
    assert_eq!(migrated.state, old.state);
    assert_eq!(version(&dir), CURRENT_STORE_VERSION);
    assert_eq!(before, raw_data(&dir));
    let repeat = RunStore::migrate(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    assert_eq!(repeat.state, old.state);
    assert_eq!(before, raw_data(&dir));
    assert!(!dir.join("adapter.sqlite3").exists());
    let writer = RunStore::open(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    assert_eq!(writer.view().state.epoch, old.state.epoch + 1);
    assert_eq!(writer.view().state.questions, old.state.questions);
    writer.close().await.unwrap();
}
#[tokio::test]
async fn legacy_reader_gate_accepts_genuine_v1_and_refuses_v2_without_downgrade() {
    let (root, dir) = fixture();
    assert!(
        legacy_version_gate::check(&Connection::open(dir.join("run.sqlite3")).unwrap()).is_ok()
    );
    RunStore::migrate(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    let before = raw_data(&dir);
    assert!(
        legacy_version_gate::check(&Connection::open(dir.join("run.sqlite3")).unwrap())
            .unwrap_err()
            .contains("unsupported run-store version")
    );
    assert_eq!(version(&dir), CURRENT_STORE_VERSION);
    assert_eq!(before, raw_data(&dir));
    assert!(!dir.join("adapter.sqlite3").exists());
}

#[tokio::test]
async fn migration_faults_leave_one_complete_version_and_no_logical_progress_change() {
    for (fault, expected_version) in [
        (CommitFault::Before, 1),
        (CommitFault::During, 1),
        (CommitFault::AfterCommit, CURRENT_STORE_VERSION),
    ] {
        let (root, dir) = fixture();
        let before = raw_data(&dir);
        let old = RunStore::inspect(root.path(), &run()).await.unwrap();
        let faults = FailureInjector::default();
        faults.next_transition("migration", fault);
        assert!(
            RunStore::migrate_with_faults(root.path(), &run(), "project", "environment", faults)
                .await
                .is_err()
        );
        assert_eq!(version(&dir), expected_version);
        assert_eq!(before, raw_data(&dir));
        let view = RunStore::inspect(root.path(), &run()).await.unwrap();
        assert_eq!(view.state, old.state);
        assert_eq!(view.header, old.header);
        let view = RunStore::migrate(root.path(), &run(), "project", "environment")
            .await
            .unwrap();
        assert_eq!(view.store_version, CURRENT_STORE_VERSION);
        assert_eq!(view.state, old.state);
    }
}
#[tokio::test]
async fn migration_refuses_wrong_environment_corruption_and_existing_writer() {
    let (root, dir) = fixture();
    let before = raw_data(&dir);
    assert!(
        RunStore::migrate(root.path(), &run(), "wrong-project", "environment")
            .await
            .is_err()
    );
    assert!(
        RunStore::migrate(root.path(), &run(), "project", "wrong-environment")
            .await
            .is_err()
    );
    assert_eq!(version(&dir), 1);
    assert_eq!(before, raw_data(&dir));
    let db = Connection::open(dir.join("run.sqlite3")).unwrap();
    db.execute("UPDATE frozen SET data='{}'", []).unwrap();
    drop(db);
    assert!(
        RunStore::migrate(root.path(), &run(), "project", "environment")
            .await
            .is_err()
    );
    assert_eq!(version(&dir), 1);
    let (root, _) = fixture();
    RunStore::migrate(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    let writer = RunStore::open(root.path(), &run(), "project", "environment")
        .await
        .unwrap();
    assert!(
        RunStore::migrate(root.path(), &run(), "project", "environment")
            .await
            .unwrap_err()
            .contains("writer")
    );
    writer.close().await.unwrap();
    let fresh = tempfile::tempdir().unwrap();
    assert!(
        RunStore::migrate(fresh.path(), &run(), "project", "environment")
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(fresh.path()).unwrap().count(), 0);
}
#[tokio::test]
async fn a_signal_cannot_be_smuggled_into_a_legacy_store_by_a_new_reader() {
    let (root, dir) = fixture();
    let db = Connection::open(dir.join("run.sqlite3")).unwrap();
    let (id, bytes): (String, Vec<u8>) = db
        .query_row(
            "SELECT id,data FROM visits WHERE json_extract(data,'$.node')='zero'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let mut visit: Visit = serde_json::from_slice(&bytes).unwrap();
    visit.completion = Some(Completion::CommandSignaled {
        signal: SignalNumber::new(15).unwrap(),
        core_dumped: false,
    });
    db.execute(
        "UPDATE visits SET data=? WHERE id=?",
        rusqlite::params![serde_json::to_vec(&visit).unwrap(), id],
    )
    .unwrap();
    drop(db);
    assert!(
        RunStore::inspect(root.path(), &run())
            .await
            .unwrap_err()
            .contains("legacy")
    );
    assert!(
        RunStore::migrate(root.path(), &run(), "project", "environment")
            .await
            .is_err()
    );
    assert_eq!(version(&dir), 1);
}
#[tokio::test]
async fn new_v2_store_roundtrips_real_signal_facts_through_runner_history() {
    let (root, _) = fixture();
    let mut legacy = RunStore::inspect(root.path(), &run()).await.unwrap().header;
    let graph = Workflow {
        id: "signal".into(),
        entry: "work".into(),
        nodes: vec![
            Node::Command {
                id: "work".into(),
                argv: vec!["NEVER_EXECUTED".into()],
                context: Context::Proposal,
            },
            Node::Terminal {
                id: "done".into(),
                label: "Done".into(),
                result: agentic_delivery_manager::model::TerminalResult::Succeeded,
            },
        ],
        routes: ["exited_zero", "exited_nonzero", "launch_error"]
            .into_iter()
            .map(|outcome| Route {
                source: "work".into(),
                outcome: outcome.into(),
                target: "done".into(),
                max_traversals: None,
                limit_scope: None,
                on_limit: None,
            })
            .collect(),
        max_runtime_seconds: None,
        count_human_wait: false,
        on_runtime_limit: None,
        triggers: vec![],
        backlog: None,
    };
    let factory = Arc::make_mut(&mut legacy.factory);
    factory.workflows.clear();
    factory.workflows.insert(
        "signal".into(),
        SourcedWorkflow {
            source: "fixture".into(),
            graph,
        },
    );
    let header = FrozenRun::new(
        (*legacy.factory).clone(),
        "signal",
        RunId::new("signal-run").unwrap(),
        ProposalId::new("p").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    let store = RunStore::create(root.path(), header.clone()).await.unwrap();
    assert_eq!(store.view().store_version, CURRENT_STORE_VERSION);
    let closed = store.closed();
    let fake = FakeExecutor::default();
    fake.register_run(header.run.clone());
    let receipt = Completion::CommandSignaled {
        signal: SignalNumber::new(15).unwrap(),
        core_dumped: false,
    };
    fake.script("work", [Evidence::Completed(receipt.clone())]);
    let (mut handle, task) = Runner::spawn(
        store,
        Arc::new(fake),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = handle.status();
            assert!(status.problem.is_none());
            if matches!(status.view.state.phase, Phase::Completed { .. }) {
                break;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    let view = RunStore::inspect(root.path(), &header.run).await.unwrap();
    let page = RunStore::history(root.path(), &header.run, view.state.revision, 0, 100)
        .await
        .unwrap();
    assert!(
        page.visits
            .iter()
            .any(|v| v.completion.as_ref() == Some(&receipt))
    );
    assert_eq!(view.store_version, CURRENT_STORE_VERSION);
}
