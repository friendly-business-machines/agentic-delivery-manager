use agentic_delivery_manager::{
    model::ResolvedFactory,
    run_store::RunStore,
    runner::{Handle, Options, Runner, Status, fakes::*, ports::*, records::*},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/issue-legacy-v1")
}
fn bytes(name: &str) -> Vec<u8> {
    fs::read(fixture().join(name)).unwrap()
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn header() -> FrozenRun {
    serde_json::from_slice(&bytes("frozen-run.json")).unwrap()
}
fn restore() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let dir = root.path().join(digest(h.run.as_str().as_bytes()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("run.sqlite3"), bytes("run.sqlite3")).unwrap();
    fs::write(dir.join("writer.lock"), []).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        for file in ["run.sqlite3", "writer.lock"] {
            fs::set_permissions(dir.join(file), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
    root
}
async fn wait(handle: &mut Handle, condition: impl Fn(&Status) -> bool) -> Status {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = handle.status();
            assert!(status.problem.is_none(), "{:?}", status.problem);
            if status.ready && condition(&status) {
                return status;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
#[test]
fn legacy_fixture_provenance_and_every_recorded_digest_match() {
    let provenance: Value = serde_json::from_slice(&bytes("provenance.json")).unwrap();
    assert_eq!(
        provenance["source_commit"],
        "495872cc3f660f547dd78fc70fd9f0c373793154"
    );
    assert_eq!(
        provenance["source_tree"],
        "fe4c70fd5d9fddd3eef990087f8856643fccbf06"
    );
    assert_eq!(
        provenance["cargo_lock_sha256"],
        digest(&bytes("source-Cargo.lock"))
    );
    let files = provenance["sha256"].as_object().unwrap();
    assert_eq!(files.len(), 9);
    for (name, expected) in files {
        assert!(!name.contains('/') && !name.contains('\\'));
        assert_eq!(
            expected.as_str().unwrap(),
            digest(&bytes(name)),
            "fixture {name} changed"
        );
    }
}
#[test]
fn original_factory_and_header_keep_their_canonical_bytes_and_fingerprints() {
    let original = bytes("factory.canonical.json");
    let factory: ResolvedFactory = serde_json::from_slice(&original).unwrap();
    assert_eq!(factory.schema_version, 1);
    assert_eq!(factory.canonical_bytes().unwrap(), original);
    assert_eq!(
        factory.fingerprint().unwrap().as_bytes(),
        bytes("factory.fingerprint")
    );
    let h = header();
    h.validate().unwrap();
    assert_eq!(h.format_version, 1);
    assert_eq!(h.factory.fingerprint().unwrap(), h.fingerprint);
    assert_eq!(serde_json::to_vec(&h).unwrap(), bytes("frozen-run.json"));
}
#[tokio::test]
async fn original_sqlite_snapshot_is_inspectable_without_rewriting_frozen_data() {
    let root = restore();
    let h = header();
    let before = RunStore::inspect(root.path(), &h.run).await.unwrap();
    let expected: RunState = serde_json::from_slice(&bytes("interrupted-state.json")).unwrap();
    assert_eq!(before.header, h);
    assert_eq!(before.state, expected);
    assert_eq!(expected.phase, Phase::Paused);
    let history = RunStore::history(root.path(), &h.run, before.state.revision, 0, 100)
        .await
        .unwrap();
    let expected_history: Vec<Visit> = serde_json::from_slice(&bytes("history.json")).unwrap();
    assert_eq!(history.visits, expected_history);
    assert_eq!(history.visits[0].node, "before");
    assert_eq!(
        history.visits[0].completion,
        Some(Completion::Command { exit: Some(0) })
    );
    assert_eq!(history.visits[1].node, "hold");
    assert_eq!(history.visits[1].completion, None);
    let trace: Value = serde_json::from_slice(&bytes("interrupted-trace.json")).unwrap();
    assert_eq!(
        trace,
        serde_json::json!([{"node":"before","visit":"visit-2","operation":"operation-3"}])
    );
    let db = rusqlite::Connection::open(
        root.path()
            .join(digest(h.run.as_str().as_bytes()))
            .join("run.sqlite3"),
    )
    .unwrap();
    let saved: Vec<u8> = db
        .query_row("SELECT data FROM frozen WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(saved, bytes("frozen-run.json"));
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
}
#[tokio::test]
async fn original_interrupted_run_resumes_without_repeating_completed_work() {
    let root = restore();
    let h = header();
    let state: RunState = serde_json::from_slice(&bytes("interrupted-state.json")).unwrap();
    let question = state.questions.values().next().unwrap().clone();
    let refusal = RunStore::open(root.path(), &h.run, "legacy-project", "legacy-environment")
        .await
        .err()
        .expect("legacy execution must require explicit migration");
    assert!(refusal.contains("explicit migration"));
    let inspected = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(inspected.store_version, 1);
    assert_eq!(inspected.header, h);
    assert_eq!(inspected.state, state);
    let migrated = RunStore::migrate(root.path(), &h.run, "legacy-project", "legacy-environment")
        .await
        .unwrap();
    assert_eq!(
        migrated.store_version,
        agentic_delivery_manager::run_store::CURRENT_STORE_VERSION
    );
    assert_eq!(migrated.header, h);
    assert_eq!(migrated.state, state);
    assert!(migrated.issues.operations.is_empty());
    assert_eq!(
        serde_json::to_vec(&migrated.header).unwrap(),
        bytes("frozen-run.json")
    );
    let store = RunStore::open(root.path(), &h.run, "legacy-project", "legacy-environment")
        .await
        .unwrap();
    assert_eq!(store.view().header, h);
    assert_eq!(store.view().state.counters, state.counters);
    let closed = store.closed();
    let fake = FakeExecutor::default();
    fake.register_run(h.run.clone());
    fake.script(
        "after",
        [Evidence::Completed(Completion::Command { exit: Some(0) })],
    );
    let (mut handle, task) = Runner::spawn(
        store,
        Arc::new(fake.clone()),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    wait(&mut handle, |s| s.view.state.phase == Phase::Paused).await;
    assert_eq!(handle.status().view.state.questions[&question.id], question);
    handle
        .control(Control::Choice(HumanChoice {
            run: h.run.clone(),
            question: question.id,
            visit: question.visit,
            choice: "continue".into(),
        }))
        .await
        .unwrap();
    handle.control(Control::Resume).await.unwrap();
    wait(&mut handle, |s| {
        matches!(s.view.state.phase, Phase::Completed { .. })
    })
    .await;
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    let starts: Vec<_> = fake.starts().into_iter().map(|r| r.node).collect();
    assert_eq!(starts, vec!["after"]);
    let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(view.header.fingerprint, h.fingerprint);
    let history = RunStore::history(root.path(), &h.run, view.state.revision, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        history.visits.iter().filter(|v| v.node == "before").count(),
        1
    );
    assert_eq!(
        history.visits.iter().filter(|v| v.node == "hold").count(),
        1
    );
}
