use super::*;
#[tokio::test]
async fn partial_attributed_staging_can_be_rebuilt_but_changed_published_input_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let factory = factory();
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = observe(&catalog, epoch, factory, 42).await.pop().unwrap();
    let faults = StartupFailures::default();
    faults.fail_next(StartupFault::AfterStage);
    assert!(
        catalog
            .prepare_run(&accepted.id, &runs, &faults)
            .await
            .is_err()
    );
    let stage = std::fs::read_dir(runs.join(".trigger-staging"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let staged = std::fs::read_dir(stage)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap();
    std::fs::write(staged.join("run.sqlite3"), b"interrupted initialization").unwrap();
    let store = catalog
        .prepare_run(&accepted.id, &runs, &faults)
        .await
        .unwrap();
    let published = store.directory().to_owned();
    store.close().await.unwrap();
    let mut header = serde_json::to_value(&accepted.header).unwrap();
    header["starting"]["activation"] = "changed-starting-input".into();
    let db = rusqlite::Connection::open(published.join("run.sqlite3")).unwrap();
    db.execute(
        "UPDATE frozen SET data=? WHERE id=1",
        [serde_json::to_vec(&header).unwrap()],
    )
    .unwrap();
    drop(db);
    assert!(
        catalog
            .prepare_run(&accepted.id, &runs, &faults)
            .await
            .err()
            .unwrap()
            .contains("does not match")
    );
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
#[tokio::test]
async fn inspection_reports_effective_settings_observations_and_blocks_without_resolving_credentials()
 {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let mut factory = (*factory()).clone();
    factory.workflows.get_mut("delivery").unwrap().graph.backlog = Some(Backlog::Ignore);
    let factory = Arc::new(factory);
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let initial = Catalog::inspect(&path, 100).await.unwrap();
    assert!(initial.rules.iter().all(|r| r.observations.is_none()));
    assert!(
        initial
            .rules
            .iter()
            .all(|r| r.settings.backlog_source == SettingSource::Workflow
                && r.settings.backlog == Backlog::Ignore)
    );
    assert!(observe(&catalog, epoch, factory, 42).await.is_empty());
    catalog
        .discovery_status(
            epoch,
            "delivery".into(),
            "github-ready".into(),
            agentic_delivery_manager::triggers::discovery::ScanError::Incomplete,
        )
        .await
        .unwrap();
    let view = Catalog::inspect(&path, 100).await.unwrap();
    let rule = view
        .rules
        .iter()
        .find(|r| r.settings.trigger == "github-ready")
        .unwrap();
    assert!(rule.observations.as_ref().unwrap().initialized);
    assert!(rule.problem.is_some());
    assert!(
        Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
    catalog.close().await.unwrap();
    let db = rusqlite::Connection::open(path.join("catalog.sqlite3")).unwrap();
    db.execute(
        "UPDATE metadata SET data=? WHERE id=1",
        [b"{\"version\":1,\"version\":1}".as_slice()],
    )
    .unwrap();
    drop(db);
    assert!(
        Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
}
#[cfg(unix)]
#[tokio::test]
async fn catalog_symlink_or_nonprivate_roots_are_not_opened_as_fresh_history() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    let linked = root.path().join("linked");
    let catalog = Catalog::initialize(&real, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    catalog.close().await.unwrap();
    symlink(&real, &linked).unwrap();
    assert!(
        Catalog::open(&linked, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        Catalog::open(&real, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
}
