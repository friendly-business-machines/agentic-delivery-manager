use super::*;
use agentic_delivery_manager::triggers::StopHandle;

#[tokio::test]
async fn shutdown_deadline_covers_an_execution_already_stopping_through_its_handle() {
    let (root, factory) = fixture(PARTIAL);
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let fake = FakeExecutor::default();
    fake.script("first", [Evidence::Running]);
    fake.delay_cancellation(true);
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut options = limits();
    options.shutdown_deadline = Duration::from_millis(50);
    let mut controller = Foreground::start(
        catalog,
        factory,
        &runs,
        Arc::new(Reader::default()),
        Arc::new(Executions(fake.clone())),
        options,
    )
    .await
    .unwrap();
    let accepted = controller
        .invoke("flow", "operator", "stopping", None)
        .await
        .unwrap();
    controller.step().await.unwrap();
    let handle = controller.execution(&accepted.id).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while fake.starts().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let first_handle = handle.clone();
    let first_shutdown = tokio::spawn(async move { first_handle.shutdown().await });
    wait(handle, |s| s.view.state.phase == Phase::Stopping).await;
    // The second shutdown request fails immediately because the runner's input
    // channel is closed. Joining that still-live runner must retain the deadline.
    let error = tokio::time::timeout(Duration::from_millis(500), controller.shutdown())
        .await
        .expect("controller join bypassed the 50ms shutdown budget")
        .unwrap_err();
    assert!(error.contains("controller join deadline"), "{error}");
    assert!(error.contains("quiescence unconfirmed"), "{error}");
    assert!(
        tokio::time::timeout(Duration::from_secs(5), first_shutdown)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert_eq!(fake.starts().len(), 1);
    let view = Catalog::inspect_runs(&path, &runs, 100).await.unwrap();
    assert_eq!(view.activations[0].id, accepted.id);
    assert_eq!(view.activations[0].phase, ActivationPhase::Running);
    assert!(matches!(
        view.activations[0].recovery,
        RecoveryStatus::Published {
            phase: Phase::Stopping,
            checkpoint_uncertainty: true,
            ..
        }
    ));
}

#[derive(Default)]
struct StopOnRead {
    rows: Mutex<Vec<IssueRef>>,
    stop: Mutex<Option<StopHandle>>,
}
impl DetectionPort for StopOnRead {
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read<'a>(
        &'a self,
        _: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async move {
            if let Some(stop) = self.stop.lock().unwrap().take() {
                stop.request_stop();
            }
            Ok(Page {
                items: self.rows.lock().unwrap().clone(),
                continuation: None,
                completeness: Completeness::Complete,
            })
        })
    }
}
#[tokio::test]
async fn foreground_stop_preserves_committed_observations_without_accepting_late_results() {
    let (root, factory) = fixture(PARTIAL);
    let path = root.path().join("catalog");
    let reader = Arc::new(StopOnRead::default());
    let fake = FakeExecutor::default();
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &root.path().join("runs"),
        reader.clone(),
        Arc::new(Executions(fake.clone())),
        limits(),
    )
    .await
    .unwrap();
    assert!(controller.step().await.unwrap().accepted.is_empty());
    let before = Catalog::inspect(&path, 100).await.unwrap().rules[0]
        .observations
        .clone();
    *reader.rows.lock().unwrap() = vec![issue(&factory)];
    *reader.stop.lock().unwrap() = Some(controller.stop_handle());
    controller.poll_now();
    let turn = controller.step().await.unwrap();
    assert_eq!(turn.poll, PollEvent::Stopped);
    assert!(turn.accepted.is_empty());
    assert!(turn.started.is_empty());
    assert!(
        controller
            .invoke("flow", "operator", "too-late", None)
            .await
            .is_err()
    );
    controller.shutdown().await.unwrap();
    let view = Catalog::inspect(&path, 100).await.unwrap();
    assert_eq!(view.rules[0].observations, before);
    assert!(view.activations.is_empty());
    assert!(fake.starts().is_empty());
}
