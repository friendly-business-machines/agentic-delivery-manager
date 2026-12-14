#[path = "support/trigger_catalog_faults.rs"]
mod additional_faults;
#[path = "support/trigger_review_regressions.rs"]
mod review_regressions;
use agentic_delivery_manager::{
    issues::*,
    load_factory,
    model::ResolvedFactory,
    run_store::RunStore,
    runner::{Options, Runner, fakes::*, ports::MonotonicClock, records::*},
    triggers::{Backlog, catalog::*, startup::*},
};
use std::{collections::BTreeSet, path::Path, sync::Arc};
fn factory() -> Arc<ResolvedFactory> {
    let mut factory =
        load_factory(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow"))
            .unwrap();
    factory.trigger_defaults.backlog = Some(Backlog::Include);
    Arc::new(factory)
}
fn matching(factory: &ResolvedFactory, number: u64) -> BTreeSet<IssueRef> {
    BTreeSet::from([IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: factory.issue_trackers["github"].scope().unwrap(),
        native: NativeIssueId::Number {
            number,
            api_id: None,
        },
    }])
}
async fn observe(
    catalog: &Catalog,
    epoch: u64,
    factory: Arc<ResolvedFactory>,
    number: u64,
) -> Vec<Activation> {
    catalog
        .observe(
            epoch,
            factory.clone(),
            "delivery".into(),
            "github-ready".into(),
            matching(&factory, number),
        )
        .await
        .unwrap()
}
#[tokio::test]
async fn catalog_epoch_backlog_reentry_and_manual_invocation_have_no_issue_history_exclusion() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let factory = factory();
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let first = observe(&catalog, epoch, factory.clone(), 42)
        .await
        .pop()
        .unwrap();
    assert!(
        observe(&catalog, epoch, factory.clone(), 42)
            .await
            .is_empty()
    );
    catalog
        .observe(
            epoch,
            factory.clone(),
            "delivery".into(),
            "github-ready".into(),
            BTreeSet::new(),
        )
        .await
        .unwrap();
    let second = observe(&catalog, epoch, factory.clone(), 42)
        .await
        .pop()
        .unwrap();
    assert_ne!(first.id, second.id);
    assert_ne!(first.header.run, second.header.run);
    assert_eq!(
        first.starting().origin.issue(),
        second.starting().origin.issue()
    );
    let manual = catalog
        .invoke(
            epoch,
            factory.clone(),
            "manual".into(),
            "operator".into(),
            "invocation-1".into(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        catalog
            .invoke(
                epoch,
                factory.clone(),
                "manual".into(),
                "operator".into(),
                "invocation-1".into(),
                None
            )
            .await
            .unwrap(),
        manual
    );
    let another = catalog
        .invoke(
            epoch,
            factory.clone(),
            "manual".into(),
            "operator".into(),
            "invocation-2".into(),
            None,
        )
        .await
        .unwrap();
    assert_ne!(manual.header.run, another.header.run);
    assert!(
        catalog
            .invoke(
                epoch,
                factory.clone(),
                "delivery".into(),
                "operator".into(),
                "invocation-1".into(),
                None
            )
            .await
            .is_err()
    );
    assert!(
        catalog
            .invoke(
                epoch,
                factory.clone(),
                "manual".into(),
                "missing".into(),
                "invocation-3".into(),
                None
            )
            .await
            .is_err()
    );
    let snapshot = Catalog::inspect(&path, 100).await.unwrap();
    assert_eq!(snapshot.activations.len(), 4);
    assert!(
        Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
    catalog.close().await.unwrap();
    assert!(
        Catalog::open(&path, "other", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
    let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let restarted = catalog.start_epoch(factory.clone()).await.unwrap();
    assert_ne!(epoch, restarted);
    assert_eq!(
        observe(&catalog, restarted, factory.clone(), 42)
            .await
            .len(),
        1,
        "included backlog is not filtered by earlier executions"
    );
    assert!(
        catalog
            .observe(
                epoch,
                factory.clone(),
                "delivery".into(),
                "github-ready".into(),
                matching(&factory, 43)
            )
            .await
            .is_err()
    );
    let mut ignored = (*factory).clone();
    ignored.trigger_defaults.backlog = None;
    let ignored = Arc::new(ignored);
    let epoch = catalog.start_epoch(ignored.clone()).await.unwrap();
    assert!(
        observe(&catalog, epoch, ignored, 99).await.is_empty(),
        "default restart ignores downtime backlog"
    );
    catalog.close().await.unwrap();
}
#[tokio::test]
async fn acceptance_failures_preserve_atomic_observations_and_stable_accepted_activation_identity()
{
    for fault in [CatalogFault::BeforeCommit, CatalogFault::AfterCommit] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("catalog");
        let factory = factory();
        let catalog =
            Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
                .await
                .unwrap();
        let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
        catalog.failures().fail_next(fault);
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
                .is_err()
        );
        let before = Catalog::inspect(&path, 100).await.unwrap();
        assert_eq!(
            before.activations.len(),
            usize::from(fault == CatalogFault::AfterCommit)
        );
        let retried = observe(&catalog, epoch, factory, 42).await;
        assert_eq!(
            retried.len(),
            usize::from(fault == CatalogFault::BeforeCommit)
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
}
#[tokio::test]
async fn startup_recovers_each_publication_boundary_without_replacement_runs() {
    for failure in [
        Some(StartupFault::AfterStage),
        Some(StartupFault::AfterPublication),
        None,
    ] {
        let root = tempfile::tempdir().unwrap();
        let factory = factory();
        let path = root.path().join("catalog");
        let runs = root.path().join("runs");
        let catalog =
            Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
                .await
                .unwrap();
        let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
        let accepted = observe(&catalog, epoch, factory, 42).await.pop().unwrap();
        let faults = StartupFailures::default();
        if let Some(failure) = failure {
            faults.fail_next(failure);
            assert!(
                catalog
                    .prepare_run(&accepted.id, &runs, &faults)
                    .await
                    .is_err()
            );
            assert_eq!(
                catalog.get(accepted.id.clone()).await.unwrap().phase,
                ActivationPhase::Pending
            );
        } else {
            catalog.failures().fail_next(CatalogFault::AfterCommit);
            assert!(
                catalog
                    .prepare_run(&accepted.id, &runs, &faults)
                    .await
                    .is_err()
            );
            assert_eq!(
                catalog.get(accepted.id.clone()).await.unwrap().phase,
                ActivationPhase::Ready
            );
        }
        catalog.close().await.unwrap();
        let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .unwrap();
        let store = catalog
            .prepare_run(&accepted.id, &runs, &faults)
            .await
            .unwrap();
        assert_eq!(store.view().header, accepted.header);
        assert_eq!(
            store.view().header.starting.as_ref(),
            Some(accepted.starting())
        );
        store.close().await.unwrap();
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
async fn ready_store_loss_mismatch_corruption_and_missing_catalog_never_initialize_replacement_work()
 {
    let root = tempfile::tempdir().unwrap();
    let factory = factory();
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    assert!(
        Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
    assert!(!path.exists());
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = observe(&catalog, epoch, factory, 42).await.pop().unwrap();
    let store = catalog
        .prepare_run(&accepted.id, &runs, &StartupFailures::default())
        .await
        .unwrap();
    let directory = store.directory().to_owned();
    store.close().await.unwrap();
    std::fs::rename(&directory, root.path().join("retained-evidence")).unwrap();
    assert!(
        catalog
            .prepare_run(&accepted.id, &runs, &StartupFailures::default())
            .await
            .is_err()
    );
    assert!(!directory.exists());
    catalog.close().await.unwrap();
    let db = rusqlite::Connection::open(path.join("catalog.sqlite3")).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    assert!(
        Catalog::open(&path, "project", "environment", CatalogLimits::default())
            .await
            .is_err()
    );
}
#[tokio::test]
async fn pending_capacity_does_not_consume_new_matches_and_terminal_evidence_releases_capacity() {
    let root = tempfile::tempdir().unwrap();
    let factory = factory();
    let runs = root.path().join("runs");
    let catalog = Catalog::initialize(
        &root.path().join("catalog"),
        "project",
        "environment",
        CatalogLimits {
            pending: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = observe(&catalog, epoch, factory.clone(), 42)
        .await
        .pop()
        .unwrap();
    assert!(
        catalog
            .observe(
                epoch,
                factory.clone(),
                "delivery".into(),
                "github-ready".into(),
                matching(&factory, 43)
            )
            .await
            .is_err()
    );
    assert!(catalog.record_finished(&accepted.id, &runs).await.is_err());
    let store = catalog
        .prepare_run(&accepted.id, &runs, &StartupFailures::default())
        .await
        .unwrap();
    let (mut handle, task) = Runner::spawn(
        store,
        Arc::new(FakeExecutor::default()),
        Arc::new(FakeContexts::default()),
        Arc::new(MonotonicClock::default()),
        Options::default(),
    )
    .unwrap();
    while !matches!(handle.status().view.state.phase, Phase::Completed { .. }) {
        handle.changed().await.unwrap();
    }
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    catalog.record_finished(&accepted.id, &runs).await.unwrap();
    assert_eq!(observe(&catalog, epoch, factory, 43).await.len(), 1);
    assert_eq!(
        RunStore::inspect(&runs, &accepted.header.run)
            .await
            .unwrap()
            .header,
        accepted.header
    );
    catalog.close().await.unwrap();
}
