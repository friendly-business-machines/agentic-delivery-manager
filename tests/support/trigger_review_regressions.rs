use super::*;
use agentic_delivery_manager::triggers::{Criteria, StartingTrigger};

#[tokio::test]
async fn manual_retry_survives_changed_or_removed_declarations() {
    for change in ["rename", "issue_only", "remove_workflow"] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("catalog");
        let original = factory();
        let catalog =
            Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
                .await
                .unwrap();
        let epoch = catalog.start_epoch(original.clone()).await.unwrap();
        catalog.failures().fail_next(CatalogFault::AfterCommit);
        assert!(
            catalog
                .invoke(
                    epoch,
                    original.clone(),
                    "manual".into(),
                    "operator".into(),
                    "lost-ack".into(),
                    None
                )
                .await
                .is_err()
        );
        let id = Catalog::inspect(&path, 100).await.unwrap().activations[0]
            .id
            .clone();
        let accepted = catalog.get(id).await.unwrap();
        catalog.close().await.unwrap();

        let mut changed = (*original).clone();
        match change {
            "rename" => {
                changed.workflows.get_mut("manual").unwrap().graph.triggers =
                    vec![StartingTrigger::Manual {
                        id: "replacement".into(),
                    }]
            }
            "issue_only" => {
                changed.workflows.get_mut("manual").unwrap().graph.triggers =
                    vec![StartingTrigger::Issue {
                        id: "operator".into(),
                        tracker: "github".into(),
                        criteria: Criteria::MatchAll,
                        reactivate_on_reentry: true,
                    }]
            }
            "remove_workflow" => {
                changed.workflows.remove("manual");
            }
            _ => unreachable!(),
        }
        let changed = Arc::new(changed);
        let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .unwrap();
        let epoch = catalog.start_epoch(changed.clone()).await.unwrap();
        let retried = catalog
            .invoke(
                epoch,
                changed.clone(),
                "manual".into(),
                "operator".into(),
                "lost-ack".into(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(retried, accepted, "{change}");
        assert_eq!(retried.header.fingerprint, original.fingerprint().unwrap());
        assert_ne!(retried.header.fingerprint, changed.fingerprint().unwrap());
        // Lookup is recovery of accepted input, not permission for a new start.
        assert!(
            catalog
                .invoke(
                    epoch,
                    changed.clone(),
                    "manual".into(),
                    "operator".into(),
                    "new-invocation".into(),
                    None
                )
                .await
                .is_err()
        );
        for (workflow, trigger, issue) in [
            ("delivery", "operator", None),
            ("manual", "different", None),
            (
                "manual",
                "operator",
                matching(&original, 42).into_iter().next(),
            ),
        ] {
            assert!(
                catalog
                    .invoke(
                        epoch,
                        changed.clone(),
                        workflow.into(),
                        trigger.into(),
                        "lost-ack".into(),
                        issue
                    )
                    .await
                    .unwrap_err()
                    .contains("different input")
            );
        }
        assert_eq!(
            Catalog::inspect(&path, 100)
                .await
                .unwrap()
                .activations
                .len(),
            1
        );
        catalog.close().await.unwrap();
    }
}

#[tokio::test]
async fn offline_run_inspection_exposes_missing_mismatched_and_corrupt_recovery_blocks() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let factory = factory();
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = catalog
        .invoke(
            epoch,
            factory,
            "manual".into(),
            "operator".into(),
            "inspect".into(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        Catalog::inspect(&path, 100).await.unwrap().activations[0].recovery,
        RecoveryStatus::NotInspected
    );
    assert_eq!(
        Catalog::inspect_runs(&path, &runs, 100)
            .await
            .unwrap()
            .activations[0]
            .recovery,
        RecoveryStatus::Unpublished
    );
    assert!(
        !runs.exists(),
        "inspection must not initialize execution state"
    );
    let store = catalog
        .prepare_run(&accepted.id, &runs, &StartupFailures::default())
        .await
        .unwrap();
    let published = store.directory().to_owned();
    // Inspection must work while both catalog and execution writers remain held.
    assert!(matches!(
        Catalog::inspect_runs(&path, &runs, 100)
            .await
            .unwrap()
            .activations[0]
            .recovery,
        RecoveryStatus::Published { .. }
    ));
    store.close().await.unwrap();
    let retained = root.path().join("retained-run");
    std::fs::rename(&published, &retained).unwrap();
    assert!(
        catalog
            .prepare_run(&accepted.id, &runs, &StartupFailures::default())
            .await
            .is_err()
    );
    catalog.close().await.unwrap();
    let view = Catalog::inspect_runs(&path, &runs, 100).await.unwrap();
    assert_eq!(view.activations[0].phase, ActivationPhase::Ready);
    assert_eq!(
        view.activations[0].recovery,
        RecoveryStatus::Blocked(RecoveryBlock::MissingRunStore)
    );
    assert!(
        !published.exists(),
        "inspection must not repair missing ready state"
    );
    assert_eq!(view.activations[0].id, accepted.id);

    std::fs::rename(&retained, &published).unwrap();
    let mut header = serde_json::to_value(&accepted.header).unwrap();
    header["starting"]["activation"] = "different-accepted-input".into();
    let db = rusqlite::Connection::open(published.join("run.sqlite3")).unwrap();
    db.execute(
        "UPDATE frozen SET data=? WHERE id=1",
        [serde_json::to_vec(&header).unwrap()],
    )
    .unwrap();
    drop(db);
    let view = Catalog::inspect_runs(&path, &runs, 100).await.unwrap();
    assert_eq!(
        view.activations[0].recovery,
        RecoveryStatus::Blocked(RecoveryBlock::FrozenInputMismatch)
    );
    std::fs::write(
        published.join("run.sqlite3"),
        b"untrusted malformed storage must not be echoed",
    )
    .unwrap();
    let view = Catalog::inspect_runs(&path, &runs, 100).await.unwrap();
    assert_eq!(
        view.activations[0].recovery,
        RecoveryStatus::Blocked(RecoveryBlock::UnreadableRunStore)
    );
    assert!(!format!("{view:?}").contains("untrusted malformed storage"));
    assert_eq!(
        Catalog::inspect(&path, 100).await.unwrap().activations[0].recovery,
        RecoveryStatus::NotInspected
    );
}

#[tokio::test]
async fn stop_fence_rejects_completed_observations_and_new_manual_invocations() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let factory = factory();
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    catalog.stop_handle().request_stop();
    assert!(
        catalog
            .observe(
                epoch,
                factory.clone(),
                "delivery".into(),
                "github-ready".into(),
                matching(&factory, 42)
            )
            .await
            .unwrap_err()
            .contains("stopping")
    );
    assert!(
        catalog
            .invoke(
                epoch,
                factory,
                "manual".into(),
                "operator".into(),
                "stopped".into(),
                None
            )
            .await
            .unwrap_err()
            .contains("stopping")
    );
    let view = Catalog::inspect(&path, 100).await.unwrap();
    assert!(view.activations.is_empty());
    assert!(view.rules.iter().all(|rule| rule.observations.is_none()));
    catalog.close().await.unwrap();
}
