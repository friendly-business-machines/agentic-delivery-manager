use agentic_delivery_manager::{load_factory, run_store::*, runner::records::*};
use rusqlite::Connection;
use std::{path::Path, sync::Arc};
fn header() -> FrozenRun {
    FrozenRun::new(
        load_factory(Path::new("examples/proposal-factory")).unwrap(),
        "proposal-delivery",
        RunId::new("run").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn intent(state: &mut RunState) -> Visit {
    let token = state.tokens.values().next().unwrap().clone();
    let (v, ordinal) = state.allocate("visit").unwrap();
    let (op, _) = state.allocate("operation").unwrap();
    let (session, _) = state.allocate("session").unwrap();
    let visit = Visit {
        id: VisitId::new(v).unwrap(),
        ordinal,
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
    state.visits.insert(visit.id.clone(), visit.clone());
    visit
}
#[test]
fn long_lived_store_workers_do_not_starve_the_tokio_blocking_pool() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let root = tempfile::tempdir().unwrap();
            let first = header();
            let mut second = first.clone();
            second.run = RunId::new("second").unwrap();
            let a = RunStore::create(root.path(), first.clone()).await.unwrap();
            let b = RunStore::create(root.path(), second).await.unwrap();
            assert_eq!(
                RunStore::inspect(root.path(), &first.run)
                    .await
                    .unwrap()
                    .header,
                first
            );
            assert_eq!(tokio::task::spawn_blocking(|| 42).await.unwrap(), 42);
            a.close().await.unwrap();
            b.close().await.unwrap();
        })
        .await
        .expect("persistent store workers exhausted the blocking pool");
    });
}

#[tokio::test]
async fn private_store_roundtrips_frozen_factory_and_validates_before_creation() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let mut state = store.view().state.clone();
    intent(&mut state);
    let saved = store
        .commit(state, Archive::default(), "intent")
        .await
        .unwrap();
    let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(view.header, h);
    assert_eq!(view.state, saved);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(store.directory())
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
    store.close().await.unwrap();
    let reopened = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(reopened.view().state.visits.len(), 1);
    assert!(reopened.view().state.epoch > saved.epoch);
    reopened.close().await.unwrap();
    let fresh = tempfile::tempdir().unwrap();
    let mut invalid = h.clone();
    invalid.workflow = "missing".into();
    assert!(RunStore::create(fresh.path(), invalid).await.is_err());
    assert_eq!(std::fs::read_dir(fresh.path()).unwrap().count(), 0);
    let mut invalid = h;
    Arc::make_mut(&mut invalid.factory)
        .workflows
        .get_mut("proposal-delivery")
        .unwrap()
        .graph
        .entry = "missing".into();
    invalid.fingerprint = invalid.factory.fingerprint().unwrap();
    assert!(RunStore::create(fresh.path(), invalid).await.is_err());
    assert_eq!(std::fs::read_dir(fresh.path()).unwrap().count(), 0);
}
#[tokio::test]
async fn unsupported_versions_corrupt_snapshots_duplicate_keys_and_bad_frontiers_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let directory = store.directory().to_owned();
    let state = store.view().state.clone();
    store.close().await.unwrap();
    let db = Connection::open(directory.join("run.sqlite3")).unwrap();
    db.pragma_update(None, "user_version", 999).unwrap();
    assert!(
        RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .unwrap_err_string()
            .contains("version")
    );
    db.pragma_update(None, "user_version", CURRENT_STORE_VERSION)
        .unwrap();
    let mut broken = h.clone();
    broken.fingerprint = "wrong".into();
    db.execute(
        "UPDATE frozen SET data=?",
        [serde_json::to_vec(&broken).unwrap()],
    )
    .unwrap();
    assert!(
        RunStore::inspect(root.path(), &h.run)
            .await
            .unwrap_err()
            .contains("fingerprint")
    );
    db.execute(
        "UPDATE frozen SET data=?",
        [serde_json::to_vec(&h).unwrap()],
    )
    .unwrap();
    let mut broken = state.clone();
    broken.tokens.values_mut().next().unwrap().node = "missing".into();
    db.execute(
        "UPDATE state SET data=?",
        [serde_json::to_vec(&broken).unwrap()],
    )
    .unwrap();
    assert!(RunStore::inspect(root.path(), &h.run).await.is_err());
    let duplicate = String::from_utf8(serde_json::to_vec(&state).unwrap())
        .unwrap()
        .replacen("\"revision\":0", "\"revision\":0,\"revision\":0", 1);
    db.execute("UPDATE state SET data=?", [duplicate.into_bytes()])
        .unwrap();
    assert!(
        RunStore::inspect(root.path(), &h.run)
            .await
            .unwrap_err()
            .contains("duplicate")
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        1
    );
}
trait ErrorString<T> {
    fn unwrap_err_string(self) -> String;
}
impl<T> ErrorString<T> for Result<T> {
    fn unwrap_err_string(self) -> String {
        match self {
            Ok(_) => panic!("expected failure"),
            Err(e) => e,
        }
    }
}
#[cfg(unix)]
#[tokio::test]
async fn unsupported_state_paths_and_symlinked_database_are_rejected() {
    use std::{
        ffi::OsString,
        os::unix::{ffi::OsStringExt, fs::symlink},
    };
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let invalid = root.path().join(OsString::from_vec(vec![0xff]));
    assert!(
        RunStore::create(&invalid, h.clone())
            .await
            .unwrap_err_string()
            .contains("UTF-8")
    );
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let dbpath = store.directory().join("run.sqlite3");
    store.close().await.unwrap();
    let outside = tempfile::tempdir().unwrap();
    let external = outside.path().join("data");
    std::fs::rename(&dbpath, &external).unwrap();
    symlink(external, &dbpath).unwrap();
    assert!(
        RunStore::inspect(root.path(), &h.run)
            .await
            .unwrap_err()
            .contains("symlink")
    );
}
#[tokio::test]
async fn transitions_are_atomic_and_lost_acknowledgements_do_not_reset_state() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    for fault in [CommitFault::Before, CommitFault::During] {
        let mut state = store.view().state.clone();
        intent(&mut state);
        store.failure_injector().next_commit(fault);
        assert!(
            store
                .commit(state, Archive::default(), "intent")
                .await
                .is_err()
        );
        assert!(
            RunStore::inspect(root.path(), &h.run)
                .await
                .unwrap()
                .state
                .visits
                .is_empty()
        );
        let db = Connection::open(store.directory().join("run.sqlite3")).unwrap();
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM visits", [], |r| r.get::<_, u64>(0))
                .unwrap(),
            0
        );
    }
    let mut state = store.view().state.clone();
    let visit = intent(&mut state);
    let state = store
        .commit(state, Archive::default(), "intent")
        .await
        .unwrap();
    let mut next = state.clone();
    let v = next.visits.get_mut(&visit.id).unwrap();
    v.started = true;
    v.status = VisitStatus::Completed;
    v.completion = Some(Completion::Agent {
        outcome: "ready".into(),
    });
    store
        .failure_injector()
        .next_commit(CommitFault::AfterCommit);
    assert!(
        store
            .commit(next, Archive::default(), "receipt")
            .await
            .is_err()
    );
    let persisted = RunStore::inspect(root.path(), &h.run).await.unwrap();
    assert_eq!(
        persisted.state.visits[&visit.id].status,
        VisitStatus::Completed
    );
    assert!(
        store
            .commit(state, Archive::default(), "stale")
            .await
            .is_err()
    );
    store.close().await.unwrap();
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    let page = RunStore::history(root.path(), &h.run, store.view().state.revision, 0, 10)
        .await
        .unwrap();
    assert_eq!(page.visits.len(), 1);
    assert_eq!(page.visits[0].id, visit.id);
    store.close().await.unwrap();
}
#[tokio::test]
async fn local_writer_is_exclusive_while_readers_observe_committed_revisions() {
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    assert!(
        RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    let before = RunStore::inspect(root.path(), &h.run).await.unwrap();
    let mut state = before.state.clone();
    state.pause_reason = Some("checkpoint".into());
    let after = store
        .commit(state, Archive::default(), "checkpoint")
        .await
        .unwrap();
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().state,
        after
    );
    assert!(
        RunStore::history(root.path(), &h.run, before.state.revision, 0, 10)
            .await
            .is_err()
    );
    store.close().await.unwrap();
    assert!(
        RunStore::open(root.path(), &h.run, "wrong-project", "environment")
            .await
            .is_err()
    );
    assert!(
        RunStore::open(root.path(), &h.run, "project", "different-environment")
            .await
            .is_err()
    );
}
#[tokio::test]
async fn receipt_cursor_and_counter_commit_together_and_cannot_be_rewritten() {
    use agentic_delivery_manager::decisions::{ExecutionContext, TraversalCounts};
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let mut store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let mut base = store.view().state.clone();
    let token = base.tokens.values_mut().next().unwrap();
    token.node = "assess".into();
    token.context.task = Some(TaskId::new("task-a").unwrap());
    let original = intent(&mut base);
    let base = store
        .commit(base, Archive::default(), "intent")
        .await
        .unwrap();
    let mut completed = original.clone();
    completed.started = true;
    completed.status = VisitStatus::Completed;
    completed.completion = Some(Completion::Agent {
        outcome: "rework".into(),
    });
    let mut candidate = base.clone();
    let mut counts = TraversalCounts::restore(&base.counters, [h.graph()]).unwrap();
    counts
        .take(
            h.graph(),
            "assess",
            Some("rework"),
            &ExecutionContext {
                run: h.run.as_str(),
                proposal: h.proposal.as_str(),
                task: Some("task-a"),
            },
        )
        .unwrap();
    candidate.counters = counts.records();
    candidate.visits.clear();
    let token = candidate.tokens.values_mut().next().unwrap();
    token.node = "implement".into();
    token.position = TokenPosition::Ready;
    let archive = Archive {
        visits: vec![completed.clone()],
        ..Archive::default()
    };
    store.failure_injector().next_commit(CommitFault::During);
    assert!(
        store
            .commit(candidate.clone(), archive.clone(), "transition")
            .await
            .is_err()
    );
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().state,
        base
    );
    let state = store
        .commit(candidate, archive, "transition")
        .await
        .unwrap();
    assert_eq!(state.counters[0].count, 1);
    assert_eq!(state.tokens.values().next().unwrap().node, "implement");
    let mut reset = state.clone();
    reset.counters.clear();
    assert!(
        store
            .commit(reset, Archive::default(), "reset counters")
            .await
            .is_err()
    );
    assert!(
        store
            .commit(base, Archive::default(), "duplicate")
            .await
            .is_err()
    );
    completed.completion = Some(Completion::Agent {
        outcome: "accepted".into(),
    });
    assert!(
        store
            .commit(
                state.clone(),
                Archive {
                    visits: vec![completed],
                    ..Archive::default()
                },
                "overwrite"
            )
            .await
            .is_err()
    );
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().state,
        state
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn writer_process_helper() {
    use std::io::Write;
    let Some(root) = std::env::var_os("ADM_TEST_RUN_STORE_CHILD_ROOT") else {
        return;
    };
    let store = RunStore::open(
        Path::new(&root),
        &RunId::new("run").unwrap(),
        "project",
        "environment",
    )
    .await
    .unwrap();
    println!("ADM_LOCK_READY");
    std::io::stdout().flush().unwrap();
    std::future::pending::<()>().await;
    store.close().await.unwrap();
}

#[tokio::test]
async fn killed_controller_releases_os_lock_and_new_epoch_rejects_stale_state() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let root = tempfile::tempdir().unwrap();
    let h = header();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    let stale = store.view().state.clone();
    store.close().await.unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "writer_process_helper", "--nocapture"])
        .env("ADM_TEST_RUN_STORE_CHILD_ROOT", root.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let ready = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .any(|line| line.unwrap().contains("ADM_LOCK_READY"));
    assert!(ready, "helper exited before acquiring ownership");
    assert!(
        RunStore::open(root.path(), &h.run, "project", "environment")
            .await
            .is_err()
    );
    child.kill().unwrap();
    child.wait().unwrap();
    let mut replacement = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert!(replacement.view().state.epoch > stale.epoch);
    assert!(
        replacement
            .commit(stale, Archive::default(), "stale writer")
            .await
            .is_err()
    );
    replacement.close().await.unwrap();
}

#[tokio::test]
async fn inspection_and_reopen_keep_captured_sources_after_original_definitions_disappear() {
    fn copy_tree(source: &Path, destination: &Path) {
        std::fs::create_dir_all(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let target = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let project = tempfile::tempdir().unwrap();
    copy_tree(
        Path::new("examples/proposal-factory/.adm"),
        &project.path().join(".adm"),
    );
    let mut h = header();
    h.factory = Arc::new(load_factory(project.path()).unwrap());
    h.fingerprint = h.factory.fingerprint().unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    store.close().await.unwrap();
    std::fs::write(project.path().join(".adm/prompts/reviewer.md"), "changed").unwrap();
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().header,
        h
    );
    std::fs::remove_dir_all(project.path().join(".adm")).unwrap();
    let view = RunStore::inspect(root.path(), &h.run).await.unwrap();
    let store = RunStore::open(root.path(), &h.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(store.view().header, h);
    assert_eq!(
        view.header.factory.skills["code-review"].files,
        h.factory.skills["code-review"].files
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn captured_metadata_preserves_json_numbers() {
    let root = tempfile::tempdir().unwrap();
    let mut h = header();
    Arc::make_mut(&mut h.factory)
        .skills
        .get_mut("code-review")
        .unwrap()
        .metadata["number"] = serde_json::json!(0.5);
    h.fingerprint = h.factory.fingerprint().unwrap();
    let store = RunStore::create(root.path(), h.clone()).await.unwrap();
    assert_eq!(
        RunStore::inspect(root.path(), &h.run).await.unwrap().header,
        h
    );
    store.close().await.unwrap();
}
