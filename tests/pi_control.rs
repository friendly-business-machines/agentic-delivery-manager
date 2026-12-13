#![cfg(unix)]
#[path = "support/protocol_fixture.rs"]
mod fixture;
#[path = "support/receipt_fixture.rs"]
#[allow(dead_code)]
mod receipts;
use agentic_delivery_manager::{
    adapters::{
        contracts::*,
        ledger::*,
        lifecycle::*,
        pi::{control::*, profile::*},
        scope::*,
        transport::*,
    },
    run_store::{Archive, CommitFault, RunStore},
    runner::{ports::*, records::*},
};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
struct Test {
    f: receipts::Fixture,
    control: Arc<PiNativeControl>,
    peer: RpcPeer,
    _events: RpcEvents,
    owner: RpcOwner,
    record: OperationRecord,
    gate: InputGate,
}
impl Test {
    async fn new(mode: &str, options: TransportOptions, deadline: Duration) -> Self {
        let f = receipts::Fixture::with_acceptance(false).await;
        let (peer, events, owner) =
            fixture::attached_scope(options, mode, Some(f.proof.scope.scope.clone()));
        let record =
            f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
        let control = Arc::new(PiNativeControl::new(4, deadline).unwrap());
        let gate = InputGate::new();
        let expected = SessionExpectation {
            id: "session".into(),
            directory: "/owned/sessions".into(),
            file: Some("/owned/sessions/session.jsonl".into()),
            model: f.launch.model.clone().unwrap(),
        };
        control
            .register(
                record,
                Arc::new(f.request.clone()),
                peer.clone(),
                expected,
                gate.clone(),
            )
            .await
            .unwrap();
        let record = f
            .journal
            .accepted(
                f.request.key.clone(),
                f.request.epoch,
                NativeBinding {
                    scope: peer.scope().clone(),
                    process: Some(ProcessIdentity {
                        pid: peer.process_id(),
                        generation: peer.scope().native_generation.clone(),
                    }),
                    session: Some("session".into()),
                    session_file: Some("/owned/sessions/session.jsonl".into()),
                    request_reference: Some("controlled-native-reference".into()),
                },
            )
            .await
            .unwrap();
        Self {
            f,
            control,
            peer,
            _events: events,
            owner,
            record,
            gate,
        }
    }
    async fn counts(&self) -> serde_json::Value {
        self.peer
            .control(json!({"type":"control_counts"}))
            .await
            .unwrap()["data"]
            .clone()
    }
    async fn close(self) {
        self.owner.close().await.unwrap();
        self.f.close().await;
    }
}
// A deliberately controlled scope fixture, not a deployment provider. It can
// retain hypothetical descendant work independently of the std-only child.
struct Scope {
    reference: ScopeReference,
    active: AtomicBool,
    stops: AtomicUsize,
    closes: AtomicUsize,
}
impl Scope {
    fn observation(&self, scope: ScopeReference) -> Result<ScopeObservation> {
        if scope != self.reference {
            return Err("foreign scope".into());
        }
        Ok(ScopeObservation {
            scope,
            state: if self.active.load(Ordering::SeqCst) {
                ScopeState::Active
            } else {
                ScopeState::Quiescent { continuable: false }
            },
        })
    }
}
impl ExecutionScope for Scope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            version: 1,
            name: "scope".into(),
            hosts: ["fixture-host".into()].into(),
            stable_identity: true,
            admission_fence: true,
            managed_descendants: true,
            quiescence_evidence: true,
            independent_stop: true,
        }
    }
    fn prepare(&self, _: OperationBinding, _: LaunchBinding) -> PortFuture<'_, ScopeReference> {
        Box::pin(async { panic!("inspection cannot prepare work") })
    }
    fn spawn(&self, _: ScopeReference, _: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async { panic!("inspection cannot spawn work") })
    }
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move { self.observation(scope) })
    }
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.closes.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { self.observation(scope) })
    }
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { self.observation(scope) })
    }
}
fn joint(t: &Test, active: bool) -> (Arc<ScopeCoordinator>, Arc<Scope>) {
    let scope = Arc::new(Scope {
        reference: t.peer.scope().clone(),
        active: AtomicBool::new(active),
        stops: AtomicUsize::new(0),
        closes: AtomicUsize::new(0),
    });
    let coordinator = Arc::new(
        ScopeCoordinator::new(
            t.f.journal.clone(),
            Some(scope.clone()),
            t.control.clone(),
            "fixture-host".into(),
            Duration::from_secs(2),
            4,
        )
        .unwrap(),
    );
    coordinator.remember(t.record.clone()).unwrap();
    (coordinator, scope)
}
struct TurnTest {
    f: receipts::Fixture,
    control: Arc<PiNativeControl>,
    peer: RpcPeer,
    owner: RpcOwner,
    client: agentic_delivery_manager::adapters::pi::turn::PiTurnClient,
    turn: agentic_delivery_manager::adapters::pi::turn::PiTurnOwner,
}
impl TurnTest {
    async fn new(mode: &str) -> Self {
        use agentic_delivery_manager::adapters::pi::turn::TurnConfig;
        let f = receipts::Fixture::with_acceptance(false).await;
        let (peer, events, owner) = fixture::attached_scope(
            TransportOptions::default(),
            mode,
            Some(f.proof.scope.scope.clone()),
        );
        let record =
            f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
        let control = Arc::new(PiNativeControl::new(4, Duration::from_secs(1)).unwrap());
        let expected = SessionExpectation {
            id: "session".into(),
            directory: "/owned/sessions".into(),
            file: Some("/owned/sessions/session.jsonl".into()),
            model: f.launch.model.clone().unwrap(),
        };
        control
            .register(
                record.clone(),
                Arc::new(f.request.clone()),
                peer.clone(),
                expected,
                InputGate::new(),
            )
            .await
            .unwrap();
        let native = NativeBinding {
            scope: peer.scope().clone(),
            process: None,
            session: Some("session".into()),
            session_file: Some("/owned/sessions/session.jsonl".into()),
            request_reference: None,
        };
        let config = TurnConfig {
            request: f.request.clone(),
            record,
            journal: f.journal.clone(),
            native,
            history_cursor: None,
            prompt_bytes: 1024 * 1024,
            admission: InputGate::new(),
        };
        let (client, turn) = control.start_turn(config, events).await.unwrap();
        Self {
            f,
            control,
            peer,
            owner,
            client,
            turn,
        }
    }
    async fn wait(
        &mut self,
        ready: impl Fn(&agentic_delivery_manager::adapters::pi::events::TurnSnapshot) -> bool,
    ) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if ready(&self.client.snapshot()) {
                    break;
                }
                self.client.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
    }
    async fn joint(&self, active: bool) -> (Arc<ScopeCoordinator>, Arc<Scope>) {
        let record = self.f.journal.snapshot().await.unwrap().operations
            [&self.f.request.key.operation]
            .clone();
        let scope = Arc::new(Scope {
            reference: self.peer.scope().clone(),
            active: AtomicBool::new(active),
            stops: AtomicUsize::new(0),
            closes: AtomicUsize::new(0),
        });
        let coordinator = Arc::new(
            ScopeCoordinator::new(
                self.f.journal.clone(),
                Some(scope.clone()),
                self.control.clone(),
                "fixture-host".into(),
                Duration::from_secs(2),
                4,
            )
            .unwrap(),
        );
        coordinator.remember(record).unwrap();
        (coordinator, scope)
    }
    async fn close(self) {
        self.turn.close().await;
        self.owner.close().await.unwrap();
        self.f.close().await;
    }
}
#[tokio::test]
async fn native_declared_outcome_requires_both_terminal_halves_and_is_not_lost_to_later_stop() {
    let mut t = TurnTest::new("turn-json").await;
    t.wait(|state| state.observed_input && state.settled == Some(false))
        .await;
    t.peer
        .control(json!({"type":"release_acceptance"}))
        .await
        .unwrap();
    t.wait(|state| state.candidate().is_some()).await;
    let (coordinator, scope) = t.joint(true).await;
    assert_eq!(
        coordinator
            .inspect(t.f.request.key.clone(), 1)
            .await
            .unwrap(),
        Evidence::Running
    );
    scope.active.store(false, Ordering::SeqCst);
    let completion = Completion::Agent {
        outcome: "done".into(),
    };
    assert_eq!(
        coordinator
            .inspect(t.f.request.key.clone(), 1)
            .await
            .unwrap(),
        Evidence::Completed(completion.clone())
    );
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Completed(completion)
    );
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn late_valid_assistant_output_after_cancellation_cannot_turn_a_paused_visit_into_completion()
{
    let mut t = TurnTest::new("turn-json-late").await;
    t.wait(|state| state.acceptance.is_some()).await;
    let (coordinator, _) = t.joint(false).await;
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Suspended
    );
    t.peer
        .control(json!({"type":"release_turn"}))
        .await
        .unwrap();
    t.wait(|state| state.candidate().is_some()).await;
    assert_eq!(
        coordinator
            .inspect(t.f.request.key.clone(), 1)
            .await
            .unwrap(),
        Evidence::Suspended
    );
    let record =
        t.f.journal.snapshot().await.unwrap().operations[&t.f.request.key.operation].clone();
    assert!(matches!(record.stage, OperationStage::Quiescent { .. }));
    assert!(record.completion_proof.is_none());
    assert_eq!(
        t.peer
            .control(json!({"type":"prompt_count"}))
            .await
            .unwrap()["data"]["count"],
        1
    );
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn cancellation_closes_input_before_polling_and_uses_each_native_control() {
    let t = Test::new(
        "control-good",
        TransportOptions::default(),
        Duration::from_secs(1),
    )
    .await;
    let future = t.control.cancel(t.record.clone());
    assert!(t.gate.is_closed());
    let checkpoint = future.await.unwrap();
    assert!(matches!(
        checkpoint.state,
        NativeState::Idle { continuable: false }
    ));
    let counts = t.counts().await;
    assert_eq!(counts["clear"], 1);
    assert_eq!(counts["retry"], 1);
    assert_eq!(counts["abort"], 1);
    assert!(t.peer.exit().is_none());
    t.close().await;
}
#[tokio::test]
async fn a_full_ordinary_inspector_budget_does_not_starve_native_cancellation_or_the_final_idle_probe()
 {
    let t = Test::new(
        "control-stalled-inspect",
        TransportOptions {
            requests: 1,
            ..TransportOptions::default()
        },
        Duration::from_secs(2),
    )
    .await;
    let control = t.control.clone();
    let record = t.record.clone();
    let inspect = tokio::spawn(async move { control.inspect(record).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while t.counts().await["state"] != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!inspect.is_finished());
    let checkpoint = tokio::time::timeout(
        Duration::from_millis(500),
        t.control.cancel(t.record.clone()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(checkpoint.state, NativeState::Idle { .. }));
    assert!(!inspect.is_finished());
    t.peer
        .control(json!({"type":"release_inspection"}))
        .await
        .unwrap();
    inspect.await.unwrap().unwrap();
    let counts = t.counts().await;
    assert_eq!(counts["clear"], 1);
    assert_eq!(counts["retry"], 1);
    assert_eq!(counts["abort"], 1);
    t.close().await;
}
#[tokio::test]
async fn dropping_a_stalled_native_inspector_keeps_original_key_stop_authority_and_descendant_proof()
 {
    let t = Test::new(
        "control-stalled-inspect",
        TransportOptions {
            requests: 1,
            ..TransportOptions::default()
        },
        Duration::from_secs(2),
    )
    .await;
    let control = t.control.clone();
    let record = t.record.clone();
    let inspector = tokio::spawn(async move { control.inspect(record).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while t.counts().await["state"] != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    inspector.abort();
    let _ = inspector.await;
    let (coordinator, scope) = joint(&t, true);
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Running
    );
    scope.active.store(false, Ordering::SeqCst);
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Suspended
    );
    assert!(t.gate.is_closed());
    assert_eq!(t.record.scope.as_ref(), Some(t.peer.scope()));
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn delayed_abort_is_not_quiescence_and_canceling_an_inspector_preserves_stop_authority() {
    let t = Test::new(
        "control-delayed-abort",
        TransportOptions::default(),
        Duration::from_secs(2),
    )
    .await;
    let (coordinator, scope) = joint(&t, false);
    let copy = coordinator.clone();
    let key = t.f.request.key.clone();
    let stop = tokio::spawn(async move { copy.stop(key, 1).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while t.counts().await["abort"] != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!stop.is_finished());
    assert!(scope.stops.load(Ordering::SeqCst) > 0);
    assert!(scope.closes.load(Ordering::SeqCst) > 0);
    t.peer
        .control(json!({"type":"release_abort"}))
        .await
        .unwrap();
    assert_eq!(stop.await.unwrap().unwrap(), Evidence::Suspended);
    assert!(matches!(
        t.f.journal.snapshot().await.unwrap().operations[&t.f.request.key.operation].stage,
        OperationStage::Quiescent { continuable: false }
    ));
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn native_parent_exit_does_not_hide_active_managed_work() {
    let t = Test::new(
        "control-good",
        TransportOptions::default(),
        Duration::from_secs(1),
    )
    .await;
    let (coordinator, scope) = joint(&t, true);
    assert!(t.peer.request(json!({"type":"eof"})).await.is_err());
    let exit = tokio::time::timeout(Duration::from_secs(1), t.peer.exited())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exit.code, Some(0));
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Running
    );
    scope.active.store(false, Ordering::SeqCst);
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Suspended
    );
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn missing_controls_do_not_fake_pause_and_scope_stop_remains_independent_of_storage_failure()
{
    let t = Test::new(
        "control-no-clear",
        TransportOptions::default(),
        Duration::from_millis(75),
    )
    .await;
    let (coordinator, scope) = joint(&t, false);
    assert!(matches!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Unknown(_)
    ));
    assert!(scope.stops.load(Ordering::SeqCst) > 0);
    let counts = t.counts().await;
    assert_eq!(counts["clear"], 1);
    assert_eq!(counts["retry"], 1);
    assert_eq!(counts["abort"], 1);
    drop(coordinator);
    t.close().await;
    let t = Test::new(
        "control-good",
        TransportOptions::default(),
        Duration::from_secs(1),
    )
    .await;
    let (coordinator, scope) = joint(&t, false);
    t.f.journal
        .failure_injector()
        .next_transition("quiescence", CommitFault::Before);
    assert!(coordinator.stop(t.f.request.key.clone(), 1).await.is_err());
    assert_eq!(scope.stops.load(Ordering::SeqCst), 1);
    assert!(t.gate.is_closed());
    assert_eq!(t.counts().await["abort"], 1);
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn repeated_writer_replacement_only_rechecks_paused_native_bindings_without_new_work() {
    let mut t = Test::new(
        "control-good",
        TransportOptions::default(),
        Duration::from_secs(1),
    )
    .await;
    let (coordinator, _scope) = joint(&t, false);
    assert_eq!(
        coordinator.stop(t.f.request.key.clone(), 1).await.unwrap(),
        Evidence::Suspended
    );
    let store = t.f.store.as_mut().unwrap();
    let mut state = store.view().state.clone();
    state.phase = Phase::Paused;
    state.runtime.clock_paused = true;
    state.administrative_hold = true;
    state.clean_checkpoint = true;
    state.visits.get_mut(&t.f.request.visit).unwrap().status = VisitStatus::Suspended;
    store
        .commit(state, Archive::default(), "fixture_pause")
        .await
        .unwrap();
    for _ in 0..3 {
        t.f.store.take().unwrap().close().await.unwrap();
        let store = RunStore::open(
            t.f.root.path(),
            &t.f.request.key.run,
            "project",
            "environment",
        )
        .await
        .unwrap();
        t.f.request.epoch = store.view().state.epoch;
        let record =
            t.f.journal
                .claim(t.f.request.clone(), t.f.launch.clone())
                .await
                .unwrap();
        coordinator.remember(record.clone()).unwrap();
        assert_eq!(record.native, t.record.native);
        assert!(store.view().state.administrative_hold);
        assert_eq!(
            coordinator
                .inspect(t.f.request.key.clone(), t.f.request.epoch)
                .await
                .unwrap(),
            Evidence::Suspended
        );
        t.f.store = Some(store);
    }
    assert_eq!(t.counts().await["abort"], 1);
    assert!(t.gate.is_closed());
    drop(coordinator);
    t.close().await;
}
#[tokio::test]
async fn scope_or_process_generation_conflicts_are_refused_without_signaling_a_replacement() {
    let t = Test::new(
        "control-good",
        TransportOptions::default(),
        Duration::from_secs(1),
    )
    .await;
    let mut changed = t.record.clone();
    changed
        .native
        .as_mut()
        .unwrap()
        .process
        .as_mut()
        .unwrap()
        .generation = "reused".into();
    assert!(t.control.cancel(changed).await.is_err());
    assert!(!t.gate.is_closed());
    assert_eq!(t.counts().await["abort"], 0);
    t.close().await;
    // Exercise the ordinary shared fixture constructor as well (no workflow).
    let (_peer, _events, owner) = fixture::attached(TransportOptions::default());
    owner.close().await.unwrap();
}
