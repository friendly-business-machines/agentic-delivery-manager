use super::*;
use crate::{issues::*, triggers::Backlog};
use std::time::Duration;

async fn stopped_before_acceptance_commit(manual: bool) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let mut factory = crate::load_factory(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow"),
    )
    .unwrap();
    factory.trigger_defaults.backlog = Some(Backlog::Include);
    let factory = Arc::new(factory);
    let issue = IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: factory.issue_trackers["github"].scope().unwrap(),
        native: NativeIssueId::Number {
            number: 42,
            api_id: None,
        },
    };
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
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
    let before = Catalog::inspect(&path, 100).await.unwrap();
    let (arrived, wait) = oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    *catalog.faults.before_acceptance.lock().unwrap() = Some(Box::new(move || {
        // The entire transaction is prepared, but no acceptance has committed.
        arrived.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(10)).unwrap();
    }));
    let accept = async {
        if manual {
            catalog
                .invoke(
                    epoch,
                    factory.clone(),
                    "manual".into(),
                    "operator".into(),
                    "invocation".into(),
                    None,
                )
                .await
                .map(|_| ())
        } else {
            catalog
                .observe(
                    epoch,
                    factory.clone(),
                    "delivery".into(),
                    "github-ready".into(),
                    BTreeSet::from([issue.clone()]),
                )
                .await
                .map(|_| ())
        }
    };
    let stop = async {
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .unwrap()
            .unwrap();
        assert!(
            Catalog::inspect(&path, 100)
                .await
                .unwrap()
                .activations
                .is_empty()
        );
        catalog.stop_handle().request_stop();
        release.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(accept, stop);
    assert_eq!(result.unwrap_err(), super::super::stop::STOPPED);
    let after = Catalog::inspect(&path, 100).await.unwrap();
    assert!(after.activations.is_empty());
    for (before, after) in before.rules.iter().zip(&after.rules) {
        assert_eq!(before.observations, after.observations);
    }
    catalog.close().await.unwrap();

    let catalog = Catalog::open(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let epoch = catalog.start_epoch(factory.clone()).await.unwrap();
    let accepted = catalog
        .observe(
            epoch,
            factory,
            "delivery".into(),
            "github-ready".into(),
            BTreeSet::from([issue]),
        )
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(
        accepted.id.ends_with("-1"),
        "stopping must roll back identity allocation too"
    );
    catalog.close().await.unwrap();
}

#[tokio::test]
async fn stop_after_completed_observation_before_commit_preserves_the_prior_baseline() {
    stopped_before_acceptance_commit(false).await;
}

#[tokio::test]
async fn stop_before_manual_commit_cannot_accept_a_queued_invocation() {
    stopped_before_acceptance_commit(true).await;
}

#[tokio::test]
async fn foreground_stop_fences_the_catalog_commit_after_polling_has_completed() {
    use crate::{
        runner::ports::PortFuture,
        triggers::{Criteria, discovery::*, foreground::*, polling::PollEvent},
    };
    #[derive(Default)]
    struct Reader(Mutex<Vec<IssueRef>>);
    impl DetectionPort for Reader {
        fn read<'a>(
            &'a self,
            _: &'a integrations::DiscoveryRead,
            _: &'a TrackerConnection,
        ) -> ReadFuture<'a, Page<IssueRef>> {
            Box::pin(async {
                Ok(Page {
                    items: self.0.lock().unwrap().clone(),
                    continuation: None,
                    completeness: Completeness::Complete,
                })
            })
        }
        fn settle(&self) -> ReadFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
    }
    struct NoExecutions;
    impl ExecutionFactory for NoExecutions {
        fn prepare<'a>(&'a self, _: &'a Activation) -> PortFuture<'a, ExecutionSetup> {
            Box::pin(async { panic!("a fenced activation must not reach execution preparation") })
        }
    }
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let mut factory = crate::load_factory(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow"),
    )
    .unwrap();
    factory.workflows.remove("manual");
    factory
        .workflows
        .get_mut("delivery")
        .unwrap()
        .graph
        .triggers = vec![StartingTrigger::Issue {
        id: "ready".into(),
        tracker: "github".into(),
        criteria: Criteria::MatchAll,
        reactivate_on_reentry: true,
    }];
    let issue = IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: factory.issue_trackers["github"].scope().unwrap(),
        native: NativeIssueId::Number {
            number: 42,
            api_id: None,
        },
    };
    let catalog = Catalog::initialize(&path, "project", "environment", CatalogLimits::default())
        .await
        .unwrap();
    let reader = Arc::new(Reader::default());
    let mut foreground = Foreground::start(
        catalog,
        Arc::new(factory),
        &runs,
        reader.clone(),
        Arc::new(NoExecutions),
        ForegroundLimits::default(),
    )
    .await
    .unwrap();
    assert!(foreground.step().await.unwrap().accepted.is_empty());
    let before = Catalog::inspect(&path, 100).await.unwrap().rules[0]
        .observations
        .clone();
    *reader.0.lock().unwrap() = vec![issue];
    let (arrived, wait) = oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    *foreground
        .catalog()
        .faults
        .before_acceptance
        .lock()
        .unwrap() = Some(Box::new(move || {
        arrived.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(10)).unwrap();
    }));
    let stop = foreground.stop_handle();
    foreground.poll_now();
    let stopping = async {
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .unwrap()
            .unwrap();
        assert!(
            Catalog::inspect(&path, 100)
                .await
                .unwrap()
                .activations
                .is_empty()
        );
        stop.request_stop();
        release.send(()).unwrap();
    };
    let (turn, ()) = tokio::join!(foreground.step(), stopping);
    let turn = turn.unwrap();
    assert_eq!(turn.poll, PollEvent::Stopped);
    assert!(turn.accepted.is_empty());
    assert!(turn.started.is_empty());
    foreground.shutdown().await.unwrap();
    let view = Catalog::inspect(&path, 100).await.unwrap();
    assert!(view.activations.is_empty());
    assert_eq!(view.rules[0].observations, before);
    assert!(!runs.exists());
}

#[test]
fn stop_returns_only_after_an_already_committing_acceptance_finishes() {
    let stop = StopHandle::default();
    let committing = stop.clone();
    let (entered, wait) = std::sync::mpsc::channel();
    let (release, gate) = std::sync::mpsc::channel();
    let commit = std::thread::spawn(move || {
        committing
            .commit(|| {
                entered.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(())
            })
            .unwrap();
    });
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    let stopping = stop.clone();
    let (done, stopped) = std::sync::mpsc::channel();
    let task = std::thread::spawn(move || {
        stopping.request_stop();
        done.send(()).unwrap();
    });
    assert!(stopped.recv_timeout(Duration::from_millis(10)).is_err());
    release.send(()).unwrap();
    stopped.recv_timeout(Duration::from_secs(10)).unwrap();
    commit.join().unwrap();
    task.join().unwrap();
    assert!(stop.is_requested());
    assert_eq!(
        stop.commit(|| Ok(())).unwrap_err(),
        super::super::stop::STOPPED
    );
}
