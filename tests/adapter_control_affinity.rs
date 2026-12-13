#[allow(dead_code)]
#[path = "support/receipt_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{
        ledger::*,
        lifecycle::*,
        scope::*,
        service::{ServiceOptions, ServicePort},
    },
    run_store::RunStore,
    runner::ports::*,
};
use fixture::Fixture;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Default)]
struct Effects {
    native: AtomicUsize,
    scope: AtomicUsize,
}
struct Scope(Arc<Effects>);
impl Scope {
    fn observed(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.0.scope.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let state = if scope.native_generation == "replacement-generation" {
                ScopeState::Unknown("synthetic replacement has no settlement proof".into())
            } else {
                ScopeState::NeverAdmitted
            };
            Ok(ScopeObservation { scope, state })
        })
    }
}
impl ExecutionScope for Scope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            name: "scope".into(),
            version: 1,
            hosts: ["fixture-host".into()].into(),
            stable_identity: true,
            managed_descendants: true,
            independent_stop: true,
            admission_fence: true,
            quiescence_evidence: true,
        }
    }
    fn prepare(
        &self,
        _: agentic_delivery_manager::adapters::contracts::OperationBinding,
        _: agentic_delivery_manager::adapters::contracts::LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        Box::pin(async { panic!("control must not prepare") })
    }
    fn spawn(&self, _: ScopeReference, _: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async { panic!("control must not spawn") })
    }
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.observed(scope)
    }
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.observed(scope)
    }
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        self.observed(scope)
    }
}
struct Native(Arc<Effects>);
impl NativeControl for Native {
    fn inspect(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        self.cancel(record)
    }
    fn cancel(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        self.0.native.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            Ok(NativeCheckpoint {
                binding: record.binding,
                native: record.native,
                state: NativeState::NeverStarted,
            })
        })
    }
}
struct Port(ScopeCoordinator);
impl ExecutionPort for Port {
    fn start(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { panic!("affinity test must not start") })
    }
    fn reattach(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { panic!("affinity test must not reattach") })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.0.inspect(control.key, control.epoch)
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.0.stop(control.key, control.epoch)
    }
}
async fn coordinator(f: &Fixture) -> (ScopeCoordinator, Arc<Effects>, OperationRecord) {
    let effects = Arc::new(Effects::default());
    let coordinator = ScopeCoordinator::new(
        f.journal.clone(),
        Some(Arc::new(Scope(effects.clone()))),
        Arc::new(Native(effects.clone())),
        "fixture-host".into(),
        Duration::from_secs(1),
        16,
    )
    .unwrap();
    let record = f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
    coordinator.remember(record.clone()).unwrap();
    (coordinator, effects, record)
}

// The owned service deliberately does not see the metadata-only generation
// replacement below. Affinity must survive the native handoff itself, not just
// the service's earlier/later queue sequence or a post-effect journal rejection.
#[tokio::test]
async fn owned_controls_cannot_follow_a_new_native_generation_even_in_the_same_epoch() {
    let f = Fixture::with_acceptance(false).await;
    let (coordinator, effects, record) = coordinator(&f).await;
    let (port, owner) = ServicePort::spawn(
        Arc::new(Port(coordinator.clone())),
        ServiceOptions::default(),
    )
    .unwrap();
    assert_eq!(
        port.suspend(f.request.control()).await.unwrap(),
        Evidence::NeverStarted
    );
    let old_stop = port.suspend(f.request.control());
    let old_inspect = port.inspect(f.request.control());
    let before_native = effects.native.load(Ordering::SeqCst);
    let before_scope = effects.scope.load(Ordering::SeqCst);
    let fresh = coordinator
        .reserve_admission(record.binding.clone())
        .unwrap();
    let mut scope = record.scope.unwrap();
    scope.instance = "replacement".into();
    scope.native_generation = "replacement-generation".into();
    let next = f
        .journal
        .admit(f.request.key.clone(), 1, scope)
        .await
        .unwrap();
    coordinator.remember(next.clone()).unwrap();
    fresh.enter().unwrap();
    assert!(old_stop.await.unwrap_err().contains("superseded"));
    assert!(old_inspect.await.unwrap_err().contains("generation"));
    assert_eq!(
        effects.native.load(Ordering::SeqCst),
        before_native,
        "no native callback may execute before stale rejection"
    );
    assert_eq!(
        effects.scope.load(Ordering::SeqCst),
        before_scope,
        "no scope callback may target the replacement"
    );
    assert!(
        fresh.check().is_ok(),
        "the old stop must not fence the replacement ticket"
    );
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation],
        next
    );
    // The replacement here is metadata and a synthetic entered ticket, not a
    // child or certified scope. Close reports uncertainty rather than fabricating
    // a stop proof for it; counters above are asserted before that cleanup attempt.
    assert_eq!(
        owner.close().await.unwrap().uncertain,
        vec![f.request.key.clone()]
    );
    drop(port);
    drop(coordinator);
    f.close().await;
}

#[tokio::test]
async fn old_epoch_controls_are_rejected_before_fencing_a_new_owner_or_native_callbacks() {
    let mut f = Fixture::with_acceptance(false).await;
    let (coordinator, effects, record) = coordinator(&f).await;
    assert_eq!(
        coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
        Evidence::NeverStarted
    );
    let deferred_stop = coordinator.stop(f.request.key.clone(), 1);
    let deferred_inspect = coordinator.inspect(f.request.key.clone(), 1);
    f.store.take().unwrap().close().await.unwrap();
    let store = RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
        .await
        .unwrap();
    let mut request = f.request.clone();
    request.epoch = store.view().state.epoch;
    assert_eq!(request.epoch, 2);
    let claimed = f
        .journal
        .claim(request.clone(), f.launch.clone())
        .await
        .unwrap();
    coordinator.remember(claimed.clone()).unwrap();
    let fresh = coordinator
        .reserve_admission(claimed.binding.clone())
        .unwrap();
    let mut scope = record.scope.unwrap();
    scope.instance = "new-owner".into();
    scope.native_generation = "new-owner-generation".into();
    let next = f
        .journal
        .admit(request.key.clone(), 2, scope)
        .await
        .unwrap();
    coordinator.remember(next.clone()).unwrap();
    fresh.enter().unwrap();
    let before_native = effects.native.load(Ordering::SeqCst);
    let before_scope = effects.scope.load(Ordering::SeqCst);
    assert!(deferred_stop.await.is_err());
    assert!(deferred_inspect.await.is_err());
    assert!(
        coordinator
            .stop(request.key.clone(), 1)
            .await
            .unwrap_err()
            .contains("epoch")
    );
    assert!(
        coordinator
            .inspect(request.key.clone(), 1)
            .await
            .unwrap_err()
            .contains("epoch")
    );
    assert!(coordinator.fence_admission(f.request.control()).is_err());
    assert_eq!(effects.native.load(Ordering::SeqCst), before_native);
    assert_eq!(effects.scope.load(Ordering::SeqCst), before_scope);
    assert!(fresh.check().is_ok());
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&request.key.operation],
        next
    );
    store.close().await.unwrap();
    drop(coordinator);
    f.close().await;
}

#[tokio::test]
async fn verified_writer_epoch_fences_retained_cleanup_before_the_driver_cache_is_rebound() {
    let mut f = Fixture::with_acceptance(false).await;
    let (coordinator, effects, record) = coordinator(&f).await;
    let ticket = coordinator.remember(record.clone()).unwrap();
    let captured = coordinator.track_generation(f.request.control()).unwrap();
    let inspect = captured.inspect();
    assert!(ticket.check().is_ok());
    f.store.take().unwrap().close().await.unwrap();
    let store = RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
        .await
        .unwrap();
    // The journal sees the actual new writer BEFORE any claim/bind callback updates
    // the driver's retained record. Error cleanup must not cancel that writer's
    // still-original execution or even close its in-memory admission barrier.
    let snapshot = f.journal.snapshot().await.unwrap();
    assert_eq!(f.journal.controller_epoch(), 2);
    assert_eq!(
        snapshot.operations[&f.request.key.operation]
            .binding
            .epoch(),
        1
    );
    assert!(captured.stop().await.is_err());
    assert!(inspect.await.is_err());
    assert!(coordinator.stop(f.request.key.clone(), 1).await.is_err());
    assert!(ticket.check().is_ok());
    assert_eq!(effects.native.load(Ordering::SeqCst), 0);
    assert_eq!(effects.scope.load(Ordering::SeqCst), 0);
    store.close().await.unwrap();
    drop(captured);
    drop(coordinator);
    f.close().await;
}
#[tokio::test]
async fn generation_changes_without_a_fresh_admission_ticket_are_refused() {
    let f = Fixture::with_acceptance(false).await;
    let (coordinator, _, mut record) = coordinator(&f).await;
    record.scope.as_mut().unwrap().native_generation = "illicit-replacement".into();
    assert!(
        coordinator
            .remember(record)
            .err()
            .unwrap()
            .contains("fresh admission")
    );
    drop(coordinator);
    f.close().await;
}
