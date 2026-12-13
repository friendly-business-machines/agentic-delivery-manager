use agentic_delivery_manager::{
    adapters::{contracts::Sha256Digest, journal::*},
    load_factory,
    run_store::{Archive, RunStore},
    runner::records::*,
};
use rusqlite::Connection;
use std::{path::Path, time::Duration};
fn header(id: &str) -> FrozenRun {
    FrozenRun::new(
        load_factory(Path::new("examples/proposal-factory")).unwrap(),
        "proposal-delivery",
        RunId::new(id).unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
#[tokio::test]
async fn explicit_registration_roundtrips_private_metadata_and_releases_ownership() {
    let root = tempfile::tempdir().unwrap();
    let h = header("run");
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let journal = AdapterJournal::create(
        root.path(),
        &h.run,
        "project",
        "environment",
        JournalLimits::default(),
    )
    .await
    .unwrap();
    let registration = journal.registration().await.unwrap();
    assert_eq!(registration.run, h.run);
    assert_eq!(registration.factory_fingerprint.as_str(), h.fingerprint);
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    assert_eq!(
        AdapterJournal::inspect_registration(root.path(), &h.run, "project", "environment")
            .await
            .unwrap(),
        registration
    );
    let closed = journal.closed();
    journal.close().await.unwrap();
    closed.wait().await.unwrap();
    let journal = AdapterJournal::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(journal.registration().await.unwrap(), registration);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["adapter.sqlite3", "adapter-writer.lock"] {
            assert_eq!(
                std::fs::metadata(journal.directory().join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
    }
    journal.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn reopening_missing_evidence_never_creates_a_replacement_journal() {
    let root = tempfile::tempdir().unwrap();
    let h = header("run");
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    assert!(
        AdapterJournal::inspect_registration(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    assert!(!store.directory().join("adapter.sqlite3").exists());
    assert!(!store.directory().join("adapter-writer.lock").exists());
    assert!(
        AdapterJournal::create(
            root.path(),
            &h.run,
            "wrong",
            "environment",
            JournalLimits::default()
        )
        .await
        .is_err()
    );
    assert!(!store.directory().join("adapter.sqlite3").exists());
    let invalid = JournalLimits {
        max_operations: 0,
        ..JournalLimits::default()
    };
    assert!(
        AdapterJournal::create(root.path(), &h.run, "project", "environment", invalid)
            .await
            .is_err()
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn registration_cannot_replace_an_existing_or_already_advanced_run() {
    let root = tempfile::tempdir().unwrap();
    let h = header("run");
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let mut state = store.view().state.clone();
    let token = state.tokens.values().next().unwrap().clone();
    let (v, n) = state.allocate("visit").unwrap();
    let (op, _) = state.allocate("operation").unwrap();
    let (session, _) = state.allocate("session").unwrap();
    let visit = Visit {
        id: VisitId::new(v).unwrap(),
        ordinal: n,
        token: token.id.clone(),
        node: token.node,
        context: token.context,
        ancestry: token.ancestry,
        lineage: token.lineage,
        operation: Some(OperationId::new(op).unwrap()),
        question: None,
        session: Some(SessionId::new(session).unwrap()),
        status: VisitStatus::Intent,
        started: false,
        completion: None,
    };
    state.tokens.get_mut(&visit.token).unwrap().position = TokenPosition::Visiting {
        visit: visit.id.clone(),
    };
    state.visits.insert(visit.id.clone(), visit);
    store
        .commit(state, Archive::default(), "fake-intent")
        .await
        .unwrap();
    assert!(
        AdapterJournal::create(
            root.path(),
            &h.run,
            "project",
            "environment",
            JournalLimits::default()
        )
        .await
        .is_err()
    );
    assert!(!store.directory().join("adapter.sqlite3").exists());
    store.close().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let journal = AdapterJournal::create(
        root.path(),
        &h.run,
        "project",
        "environment",
        JournalLimits::default(),
    )
    .await
    .unwrap();
    let path = journal.directory().join("adapter.sqlite3");
    journal.close().await.unwrap();
    let before = Sha256Digest::bytes(&std::fs::read(&path).unwrap());
    assert!(
        AdapterJournal::create(
            root.path(),
            &h.run,
            "project",
            "environment",
            JournalLimits::default()
        )
        .await
        .is_err()
    );
    assert_eq!(before, Sha256Digest::bytes(&std::fs::read(&path).unwrap()));
    store.close().await.unwrap();
}
#[tokio::test]
async fn corrupt_incompatible_and_foreign_journals_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let h = header("run");
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let journal = AdapterJournal::create(
        root.path(),
        &h.run,
        "project",
        "environment",
        JournalLimits::default(),
    )
    .await
    .unwrap();
    let path = journal.directory().join("adapter.sqlite3");
    journal.close().await.unwrap();
    let db = Connection::open(&path).unwrap();
    let bytes: Vec<u8> = db
        .query_row("SELECT data FROM registration", [], |r| r.get(0))
        .unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    db.pragma_update(None, "user_version", 1).unwrap();
    let mut bad: JournalRegistration = serde_json::from_slice(&bytes).unwrap();
    bad.factory_fingerprint = Sha256Digest::bytes(b"foreign-factory");
    db.execute(
        "UPDATE registration SET data=?",
        [serde_json::to_vec(&bad).unwrap()],
    )
    .unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    let duplicate = String::from_utf8(bytes.clone()).unwrap().replacen(
        "\"version\":1",
        "\"version\":1,\"version\":1",
        1,
    );
    db.execute("UPDATE registration SET data=?", [duplicate.into_bytes()])
        .unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    db.execute("UPDATE registration SET data=?", [vec![b'x'; 65537]])
        .unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    db.execute("UPDATE registration SET data=?", [bytes])
        .unwrap();
    db.execute("INSERT INTO operations VALUES('injected','{}')", [])
        .unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    drop(db);
    store.close().await.unwrap();
}
#[cfg(unix)]
#[tokio::test]
async fn journal_symlinks_and_nonprivate_files_are_not_followed_or_repaired() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let h = header("run");
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let journal = AdapterJournal::create(
        root.path(),
        &h.run,
        "project",
        "environment",
        JournalLimits::default(),
    )
    .await
    .unwrap();
    let path = journal.directory().join("adapter.sqlite3");
    journal.close().await.unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let other = root.path().join("outside");
    std::fs::rename(&path, &other).unwrap();
    symlink(&other, &path).unwrap();
    let before = Sha256Digest::bytes(&std::fs::read(&other).unwrap());
    assert!(
        AdapterJournal::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    assert_eq!(before, Sha256Digest::bytes(&std::fs::read(&other).unwrap()));
    store.close().await.unwrap();
}
#[test]
fn lifetime_journal_workers_do_not_exhaust_a_one_thread_blocking_pool() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let root = tempfile::tempdir().unwrap();
            let a = header("a");
            let b = header("b");
            let sa = RunStore::create(root.path(), a.clone()).await.unwrap();
            let sb = RunStore::create(root.path(), b.clone()).await.unwrap();
            let ja = AdapterJournal::create(
                root.path(),
                &a.run,
                "project",
                "environment",
                JournalLimits::default(),
            )
            .await
            .unwrap();
            let jb = AdapterJournal::create(
                root.path(),
                &b.run,
                "project",
                "environment",
                JournalLimits::default(),
            )
            .await
            .unwrap();
            assert_eq!(
                AdapterJournal::inspect_registration(root.path(), &a.run, "project", "environment")
                    .await
                    .unwrap()
                    .run,
                a.run
            );
            assert_eq!(tokio::task::spawn_blocking(|| 42).await.unwrap(), 42);
            ja.close().await.unwrap();
            jb.close().await.unwrap();
            sa.close().await.unwrap();
            sb.close().await.unwrap();
        })
        .await
        .expect("journal writers starved Tokio's finite blocking pool");
    });
}
