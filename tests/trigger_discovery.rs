use agentic_delivery_manager::{
    issues::{integrations::DiscoveryRead, *},
    triggers::{Criteria, discovery::*},
};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
    time::Duration,
};
fn config() -> TrackerConnection {
    TrackerConnection::Github {
        api_base: "https://api.github.com".into(),
        repository: "example/project".into(),
        credential_env: "UNUSED".into(),
    }
}
fn issue(n: u64) -> IssueRef {
    IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: config().scope().unwrap(),
        native: NativeIssueId::Number {
            number: n,
            api_id: None,
        },
    }
}
fn page(numbers: &[u64]) -> Page<IssueRef> {
    Page {
        items: numbers.iter().map(|n| issue(*n)).collect(),
        completeness: Completeness::Complete,
        continuation: None,
    }
}
struct Fake {
    results: Mutex<VecDeque<Result<Page<IssueRef>, ScanError>>>,
    calls: Mutex<Vec<DiscoveryRead>>,
}
impl Fake {
    fn new(results: Vec<Result<Page<IssueRef>, ScanError>>) -> Self {
        Self {
            results: Mutex::new(results.into()),
            calls: Mutex::new(vec![]),
        }
    }
}
impl DetectionPort for Fake {
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read<'a>(
        &'a self,
        request: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(request.clone());
            self.results.lock().unwrap().pop_front().unwrap()
        })
    }
}
fn scan(criteria: &Criteria) -> Scan {
    Scan::new("epoch".into(), "scan".into(), "github".into(), criteria).unwrap()
}
#[tokio::test]
async fn grouped_and_or_uses_intersection_union_and_one_match_for_both_alternatives() {
    let criteria = Criteria::And {
        conditions: vec![
            Criteria::Status {
                status: NativeStatus {
                    id: None,
                    name: Some("open".into()),
                },
            },
            Criteria::Or {
                conditions: vec![
                    Criteria::Label {
                        label: "ready".into(),
                    },
                    Criteria::Label {
                        label: "urgent".into(),
                    },
                ],
            },
        ],
    };
    let fake = Fake::new(vec![Ok(page(&[1, 2])), Ok(page(&[1])), Ok(page(&[1, 3]))]);
    let result = scan(&criteria)
        .advance(&fake, &config(), &ScanLimits::default())
        .await
        .unwrap();
    assert_eq!(result, ScanProgress::Complete(BTreeSet::from([issue(1)])));
    assert_eq!(fake.calls.lock().unwrap().len(), 3);
    assert_eq!(fake.calls.lock().unwrap()[1].query.labels, ["ready"]);
}
#[tokio::test]
async fn later_pages_are_carried_across_bounded_turns_and_id_metadata_does_not_duplicate_matches() {
    let mut first = page(&[1]);
    first.completeness = Completeness::More;
    first.continuation = Some(Continuation {
        opaque: "next".into(),
        query_fingerprint: "query".into(),
    });
    let mut second = page(&[1, 2]);
    if let NativeIssueId::Number { api_id, .. } = &mut second.items[0].native {
        *api_id = Some("additional-native-metadata".into());
    }
    let fake = Fake::new(vec![Ok(first), Ok(second)]);
    let limits = ScanLimits {
        pages_per_turn: 1,
        ..Default::default()
    };
    let mut scan = scan(&Criteria::MatchAll);
    assert_eq!(
        scan.advance(&fake, &config(), &limits).await.unwrap(),
        ScanProgress::Pending
    );
    assert_eq!(
        scan.advance(&fake, &config(), &limits).await.unwrap(),
        ScanProgress::Complete(BTreeSet::from([issue(1), issue(2)]))
    );
    assert_eq!(
        fake.calls.lock().unwrap()[1]
            .query
            .page
            .continuation
            .as_ref()
            .unwrap()
            .opaque,
        "next"
    );
    assert_eq!(
        scan.advance(&fake, &config(), &limits).await,
        Err(ScanError::Invalid)
    );
}
#[tokio::test]
async fn incomplete_failed_unsupported_cross_scope_and_repeated_cursors_never_produce_false_empty_matches()
 {
    let mut incomplete = page(&[]);
    incomplete.completeness = Completeness::Incomplete {
        reason: "provider cap".into(),
    };
    for (result, expected) in [
        (Ok(incomplete), ScanError::Incomplete),
        (Err(ScanError::Read), ScanError::Read),
        (Err(ScanError::Unsupported), ScanError::Unsupported),
    ] {
        assert_eq!(
            scan(&Criteria::MatchAll)
                .advance(&Fake::new(vec![result]), &config(), &ScanLimits::default())
                .await,
            Err(expected)
        );
    }
    let mut more = page(&[1]);
    more.completeness = Completeness::More;
    more.continuation = Some(Continuation {
        opaque: "repeat".into(),
        query_fingerprint: "query".into(),
    });
    let fake = Fake::new(vec![Ok(more.clone()), Ok(more)]);
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(&fake, &config(), &ScanLimits::default())
            .await,
        Err(ScanError::Invalid)
    );
    let mut wrong = page(&[1]);
    wrong.items[0].connection = "other".into();
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(
                &Fake::new(vec![Ok(wrong)]),
                &config(),
                &ScanLimits::default()
            )
            .await,
        Err(ScanError::Invalid)
    );
    let mut forged = page(&[]);
    forged.continuation = Some(Continuation {
        opaque: "url".into(),
        query_fingerprint: "bad".into(),
    });
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(
                &Fake::new(vec![Ok(forged)]),
                &config(),
                &ScanLimits::default()
            )
            .await,
        Err(ScanError::Invalid)
    );
}
#[tokio::test]
async fn scan_limits_are_real_and_a_failed_trigger_does_not_poison_an_independent_scan() {
    let limits = ScanLimits {
        max_items: 1,
        ..Default::default()
    };
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(&Fake::new(vec![Ok(page(&[1, 2]))]), &config(), &limits)
            .await,
        Err(ScanError::Limit)
    );
    let invalid = ScanLimits {
        pages_per_turn: 0,
        ..Default::default()
    };
    assert_eq!(invalid.validate(), Err(ScanError::Limit));
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(
                &Fake::new(vec![Err(ScanError::Read)]),
                &config(),
                &ScanLimits::default()
            )
            .await,
        Err(ScanError::Read)
    );
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(
                &Fake::new(vec![Ok(page(&[2]))]),
                &config(),
                &ScanLimits::default()
            )
            .await
            .unwrap(),
        ScanProgress::Complete(BTreeSet::from([issue(2)]))
    );
}
fn polling_factory() -> std::sync::Arc<agentic_delivery_manager::model::ResolvedFactory> {
    let mut factory = agentic_delivery_manager::load_factory(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow"),
    )
    .unwrap();
    factory
        .workflows
        .get_mut("delivery")
        .unwrap()
        .graph
        .triggers = vec![
        agentic_delivery_manager::triggers::StartingTrigger::Issue {
            id: "first".into(),
            tracker: "github".into(),
            criteria: Criteria::MatchAll,
            reactivate_on_reentry: true,
        },
        agentic_delivery_manager::triggers::StartingTrigger::Issue {
            id: "second".into(),
            tracker: "github".into(),
            criteria: Criteria::MatchAll,
            reactivate_on_reentry: true,
        },
    ];
    std::sync::Arc::new(factory)
}
#[tokio::test(start_paused = true)]
async fn foreground_turns_are_fair_and_failure_backoff_does_not_block_another_trigger() {
    use agentic_delivery_manager::triggers::polling::*;
    let mut poller =
        Poller::new(polling_factory(), "epoch".into(), PollingLimits::default()).unwrap();
    let fake = Fake::new(vec![Err(ScanError::Read), Ok(page(&[1])), Ok(page(&[2]))]);
    assert!(
        matches!(poller.step(&fake).await, PollEvent::Degraded { trigger, .. } if trigger == "first")
    );
    assert!(
        matches!(poller.step(&fake).await, PollEvent::Complete { trigger, .. } if trigger == "second")
    );
    assert_eq!(poller.step(&fake).await, PollEvent::Idle);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert!(
        matches!(poller.step(&fake).await, PollEvent::Complete { trigger, .. } if trigger == "second")
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 3);
}
struct StopDuringRead(agentic_delivery_manager::triggers::StopHandle);
impl DetectionPort for StopDuringRead {
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read<'a>(
        &'a self,
        _: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async {
            self.0.request_stop();
            Ok(page(&[1]))
        })
    }
}
#[tokio::test]
async fn stop_fences_late_poll_results_before_they_can_become_observations() {
    use agentic_delivery_manager::triggers::polling::*;
    let mut poller =
        Poller::new(polling_factory(), "epoch".into(), PollingLimits::default()).unwrap();
    let reader = StopDuringRead(poller.stop_handle());
    assert_eq!(poller.step(&reader).await, PollEvent::Stopped);
    assert_eq!(poller.step(&reader).await, PollEvent::Stopped);
}

struct Stalled {
    cancellations: Mutex<usize>,
}
impl DetectionPort for Stalled {
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read<'a>(
        &'a self,
        _: &'a DiscoveryRead,
        _: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(std::future::pending())
    }
    fn cancel<'a>(&'a self, _: &'a DiscoveryRead) -> ReadFuture<'a, ()> {
        Box::pin(async move {
            *self.cancellations.lock().unwrap() += 1;
            Ok(())
        })
    }
}
#[tokio::test(start_paused = true)]
async fn timed_out_read_is_cancelled_and_not_interpreted_as_a_nonmatch() {
    let reader = Stalled {
        cancellations: Mutex::new(0),
    };
    assert_eq!(
        scan(&Criteria::MatchAll)
            .advance(
                &reader,
                &config(),
                &ScanLimits {
                    deadline: Duration::from_secs(1),
                    ..Default::default()
                }
            )
            .await,
        Err(ScanError::Deadline)
    );
    assert_eq!(*reader.cancellations.lock().unwrap(), 1);
}
