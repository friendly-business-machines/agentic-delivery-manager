#[path = "support/receipt_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{contracts::*, ledger::*, lifecycle::*, scope::*},
    run_store::RunStore,
    runner::{ports::*, records::*},
};
use fixture::Fixture;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;
struct ControlledScope {
    reference: ScopeReference,
    state: Mutex<ScopeState>,
    stop_state: Mutex<ScopeState>,
    gate: watch::Sender<bool>,
    calls: Mutex<Vec<&'static str>>,
    reuse: AtomicBool,
    weak: AtomicBool,
    terminated: AtomicUsize,
}
impl ControlledScope {
    fn observe(&self, reference: ScopeReference, state: ScopeState) -> Result<ScopeObservation> {
        if reference != self.reference || self.reuse.load(Ordering::SeqCst) {
            return Err("owned generation no longer matches; never signal a reused PID".into());
        }
        Ok(ScopeObservation {
            scope: reference,
            state,
        })
    }
}
impl ExecutionScope for ControlledScope {
    fn profile(&self) -> ScopeProfile {
        ScopeProfile {
            name: "scope".into(),
            version: 1,
            hosts: ["fixture-host".into()].into(),
            stable_identity: true,
            managed_descendants: true,
            independent_stop: !self.weak.load(Ordering::SeqCst),
            admission_fence: true,
            quiescence_evidence: true,
        }
    }
    fn prepare(
        &self,
        _binding: OperationBinding,
        _launch: LaunchBinding,
    ) -> PortFuture<'_, ScopeReference> {
        Box::pin(async { panic!("lifecycle checks must not prepare new work") })
    }
    fn spawn(&self, _scope: ScopeReference, _spec: SpawnSpec) -> SpawnFuture<'_> {
        Box::pin(async { panic!("lifecycle checks must not launch new work") })
    }
    fn inspect(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move {
            self.calls.lock().unwrap().push("inspect");
            let mut gate = self.gate.subscribe();
            gate.wait_for(|v| *v).await.map_err(|e| e.to_string())?;
            self.observe(scope, self.state.lock().unwrap().clone())
        })
    }
    fn close_admission(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move {
            self.calls.lock().unwrap().push("close");
            self.observe(scope, self.state.lock().unwrap().clone())
        })
    }
    fn stop(&self, scope: ScopeReference) -> PortFuture<'_, ScopeObservation> {
        Box::pin(async move {
            self.calls.lock().unwrap().push("stop");
            let observed = self.observe(scope, self.stop_state.lock().unwrap().clone())?;
            self.terminated.fetch_add(1, Ordering::SeqCst);
            *self.state.lock().unwrap() = observed.state.clone();
            Ok(observed)
        })
    }
}
struct ControlledNative {
    state: Mutex<NativeState>,
    cancel_state: Mutex<NativeState>,
    reuse: AtomicBool,
    cancels: AtomicUsize,
}
impl ControlledNative {
    fn checkpoint(&self, record: OperationRecord, state: NativeState) -> NativeCheckpoint {
        let mut native = record.native;
        if self.reuse.load(Ordering::SeqCst) {
            native
                .as_mut()
                .unwrap()
                .process
                .as_mut()
                .unwrap()
                .generation = "reused-birth".into();
        }
        NativeCheckpoint {
            binding: record.binding,
            native,
            state,
        }
    }
}
impl NativeControl for ControlledNative {
    fn inspect(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        Box::pin(async move { Ok(self.checkpoint(record, self.state.lock().unwrap().clone())) })
    }
    fn cancel(&self, record: OperationRecord) -> PortFuture<'_, NativeCheckpoint> {
        Box::pin(async move {
            self.cancels.fetch_add(1, Ordering::SeqCst);
            let state = self.cancel_state.lock().unwrap().clone();
            *self.state.lock().unwrap() = state.clone();
            Ok(self.checkpoint(record, state))
        })
    }
}
async fn controlled(
    f: &Fixture,
) -> (
    Arc<ScopeCoordinator>,
    Arc<ControlledScope>,
    Arc<ControlledNative>,
    OperationRecord,
) {
    let record = f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
    let scope = Arc::new(ControlledScope {
        reference: record.scope.clone().unwrap(),
        state: Mutex::new(ScopeState::Active),
        stop_state: Mutex::new(ScopeState::Quiescent { continuable: true }),
        gate: watch::channel(true).0,
        calls: Mutex::new(vec![]),
        reuse: AtomicBool::new(false),
        weak: AtomicBool::new(false),
        terminated: AtomicUsize::new(0),
    });
    let native = Arc::new(ControlledNative {
        state: Mutex::new(NativeState::Idle { continuable: true }),
        cancel_state: Mutex::new(NativeState::Idle { continuable: true }),
        reuse: AtomicBool::new(false),
        cancels: AtomicUsize::new(0),
    });
    let coordinator = Arc::new(
        ScopeCoordinator::new(
            f.journal.clone(),
            Some(scope.clone()),
            native.clone(),
            "fixture-host".into(),
            Duration::from_secs(2),
            32,
        )
        .unwrap(),
    );
    coordinator.remember(record.clone()).unwrap();
    (coordinator, scope, native, record)
}
async fn finish<T>(f: Fixture, coordinator: T) {
    drop(coordinator);
    f.close().await;
}
#[tokio::test]
async fn a_stop_winning_before_joint_terminal_proof_blocks_a_late_completion_inspector() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    *native.state.lock().unwrap() = NativeState::Completed {
        completion: f.completion.clone(),
        terminal: f.proof.terminal.clone(),
    };
    *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: true };
    scope.gate.send_replace(false);
    let copy = coordinator.clone();
    let key = f.request.key.clone();
    let late = tokio::spawn(async move { copy.inspect(key, 1).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !scope.calls.lock().unwrap().contains(&"inspect") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    coordinator.fence_admission(f.request.control()).unwrap();
    assert_eq!(
        coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Suspended
    );
    scope.gate.send_replace(true);
    assert!(matches!(late.await.unwrap().unwrap(), Evidence::Unknown(_)));
    let record = f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
    assert!(matches!(record.stage, OperationStage::Quiescent { .. }));
    assert!(record.completion_proof.is_none());
    finish(f, coordinator).await;
}
#[tokio::test]
async fn joint_completion_claims_survive_journal_failures_and_do_not_turn_into_cancellation_outcomes()
 {
    use agentic_delivery_manager::run_store::CommitFault;
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let f = Fixture::new().await;
        let (coordinator, scope, native, _) = controlled(&f).await;
        *native.state.lock().unwrap() = NativeState::Completed {
            completion: f.completion.clone(),
            terminal: f.proof.terminal.clone(),
        };
        *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: false };
        f.journal
            .failure_injector()
            .next_transition("completion", fault);
        assert!(coordinator.inspect(f.request.key.clone(), 1).await.is_err());
        assert_eq!(
            coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
            Evidence::Completed(f.completion.clone())
        );
        assert_eq!(native.cancels.load(Ordering::SeqCst), 1);
        assert!(scope.calls.lock().unwrap().contains(&"stop"));
        assert_eq!(
            coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
            Evidence::Completed(f.completion.clone())
        );
        finish(f, coordinator).await;
    }
}
#[tokio::test]
async fn quiescence_commit_faults_retain_stop_authority_without_allowing_late_completion() {
    use agentic_delivery_manager::run_store::CommitFault;
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let f = Fixture::new().await;
        let (coordinator, scope, native, record) = controlled(&f).await;
        let ticket = coordinator.remember(record).unwrap();
        f.journal
            .failure_injector()
            .next_transition("quiescence", fault);
        assert!(coordinator.stop(f.request.key.clone(), 1).await.is_err());
        assert!(ticket.check().is_err());
        assert!(native.cancels.load(Ordering::SeqCst) > 0);
        assert!(scope.calls.lock().unwrap().contains(&"stop"));
        let stored =
            f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
        assert_eq!(
            matches!(stored.stage, OperationStage::Quiescent { .. }),
            matches!(fault, CommitFault::AfterCommit)
        );
        *native.state.lock().unwrap() = NativeState::Completed {
            completion: f.completion.clone(),
            terminal: f.proof.terminal.clone(),
        };
        *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: true };
        assert!(
            !matches!(
                coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
                Evidence::Completed(_)
            ),
            "a failed stop write must not erase the winning stop fence"
        );
        assert_eq!(
            coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
            Evidence::Suspended
        );
        finish(f, coordinator).await;
    }
}
#[tokio::test]
async fn idle_native_turn_and_final_output_do_not_settle_active_descendants_or_autonomous_work() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Running
    ));
    *native.state.lock().unwrap() = NativeState::Completed {
        completion: f.completion.clone(),
        terminal: f.proof.terminal.clone(),
    };
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Running
    ));
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
        OperationStage::Running
    );
    *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: false };
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Completed(_)
    ));
    coordinator.forget_completed(&f.request.key).unwrap();
    f.record_completion().await;
    finish(f, coordinator).await;
}
#[tokio::test]
async fn missing_native_or_scope_proof_cannot_be_replaced_by_parent_exit_or_cached_idle() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    *scope.state.lock().unwrap() = ScopeState::Unknown("unaccounted descendant".into());
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Unknown(_)
    ));
    *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: false };
    *native.state.lock().unwrap() = NativeState::Unknown {
        reason: "parent disappeared; native settlement unknown".into(),
    };
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::Unknown(_)
    ));
    assert!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation]
            .stop_proof
            .is_none()
    );
    finish(f, coordinator).await;
}
#[tokio::test]
async fn stopping_uses_independent_paths_while_scope_inspection_is_stalled() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, record) = controlled(&f).await;
    let fence = coordinator.remember(record).unwrap();
    scope.gate.send_replace(false);
    let copy = coordinator.clone();
    let key = f.request.key.clone();
    let inspect = tokio::spawn(async move { copy.inspect(key, 1).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !scope.calls.lock().unwrap().contains(&"inspect") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        tokio::time::timeout(
            Duration::from_secs(1),
            coordinator.stop(f.request.key.clone(), 1)
        )
        .await
        .unwrap()
        .unwrap(),
        Evidence::Suspended
    ));
    assert!(fence.check().is_err());
    assert_eq!(native.cancels.load(Ordering::SeqCst), 1);
    assert!(scope.calls.lock().unwrap().contains(&"close"));
    assert!(scope.calls.lock().unwrap().contains(&"stop"));
    assert!(!inspect.is_finished());
    inspect.abort();
    let _ = inspect.await;
    finish(f, coordinator).await;
}
#[tokio::test]
async fn quiescence_and_resumability_are_separate_and_require_both_continuation_proofs() {
    for (scope_continues, native_continues) in [(false, true), (true, false), (true, true)] {
        let f = Fixture::new().await;
        let (coordinator, scope, native, _) = controlled(&f).await;
        *scope.stop_state.lock().unwrap() = ScopeState::Quiescent {
            continuable: scope_continues,
        };
        *native.cancel_state.lock().unwrap() = NativeState::Idle {
            continuable: native_continues,
        };
        assert!(matches!(
            coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
            Evidence::Suspended
        ));
        let record =
            f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
        assert_eq!(
            record.stage,
            OperationStage::Quiescent {
                continuable: scope_continues && native_continues
            }
        );
        assert_eq!(
            coordinator.continuation_candidate(&record).is_ok(),
            scope_continues && native_continues
        );
        assert!(coordinator.forget_completed(&f.request.key).is_err());
        finish(f, coordinator).await;
    }
}
#[tokio::test]
async fn pid_generation_reuse_never_produces_quiescence_or_targets_the_replacement() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    *scope.state.lock().unwrap() = ScopeState::Quiescent { continuable: true };
    native.reuse.store(true, Ordering::SeqCst);
    assert!(
        coordinator
            .inspect(f.request.key.clone(), 1)
            .await
            .unwrap_err()
            .contains("generation")
    );
    native.reuse.store(false, Ordering::SeqCst);
    scope.reuse.store(true, Ordering::SeqCst);
    assert!(coordinator.stop(f.request.key.clone(), 1).await.is_err());
    assert_eq!(scope.terminated.load(Ordering::SeqCst), 0);
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
        OperationStage::Running
    );
    finish(f, coordinator).await;
}
#[tokio::test]
async fn missing_or_weak_scope_profiles_are_rejected_without_launching_anything() {
    let f = Fixture::new().await;
    let (_coordinator, scope, native, record) = controlled(&f).await;
    assert!(
        ScopeCoordinator::new(
            f.journal.clone(),
            None,
            native.clone(),
            "fixture-host".into(),
            Duration::from_secs(1),
            1
        )
        .is_err()
    );
    scope.weak.store(true, Ordering::SeqCst);
    let coordinator = ScopeCoordinator::new(
        f.journal.clone(),
        Some(scope.clone()),
        native,
        "fixture-host".into(),
        Duration::from_secs(1),
        1,
    )
    .unwrap();
    assert!(coordinator.remember(record).is_err());
    assert!(scope.calls.lock().unwrap().is_empty());
    drop(_coordinator);
    finish(f, coordinator).await;
}
#[tokio::test]
async fn degraded_scope_capability_still_gets_stop_attempts_but_cannot_supply_pause_proof() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    scope.weak.store(true, Ordering::SeqCst);
    assert!(coordinator.stop(f.request.key.clone(), 1).await.is_err());
    assert_eq!(native.cancels.load(Ordering::SeqCst), 1);
    assert_eq!(scope.terminated.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
        OperationStage::Running
    );
    finish(f, coordinator).await;
}

#[tokio::test]
async fn retained_original_scope_authority_still_attempts_stop_when_journal_writes_fail() {
    let f = Fixture::new().await;
    let (coordinator, scope, native, _) = controlled(&f).await;
    let external =
        rusqlite::Connection::open(f.journal.directory().join("adapter.sqlite3")).unwrap();
    external.pragma_update(None, "user_version", 99).unwrap();
    drop(external);
    assert!(coordinator.stop(f.request.key.clone(), 1).await.is_err());
    assert_eq!(native.cancels.load(Ordering::SeqCst), 1);
    assert_eq!(scope.terminated.load(Ordering::SeqCst), 1);
    assert!(scope.calls.lock().unwrap().contains(&"close"));
    finish(f, coordinator).await;
}
#[tokio::test]
async fn stale_inspection_snapshots_cannot_replace_newer_stop_authority_or_reopen_admission() {
    let f = Fixture::new().await;
    let (coordinator, _scope, _native, old) = controlled(&f).await;
    coordinator.stop(f.request.key.clone(), 1).await.unwrap();
    let current = f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
    assert!(current.revision > old.revision);
    assert!(coordinator.remember(old).is_err());
    assert!(coordinator.remember(current).unwrap().check().is_err());
    finish(f, coordinator).await;
}
#[tokio::test]
async fn historical_quiescence_survives_epoch_claim_without_implicitly_reopening_admission() {
    let mut f = Fixture::new().await;
    let (coordinator, _scope, _native, _) = controlled(&f).await;
    coordinator.stop(f.request.key.clone(), 1).await.unwrap();
    f.store.take().unwrap().close().await.unwrap();
    let store = RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(store.view().state.epoch, 2);
    let mut request = f.request.clone();
    request.epoch = 2;
    let record = f
        .journal
        .claim(request.clone(), f.launch.clone())
        .await
        .unwrap();
    let fence = coordinator.remember(record.clone()).unwrap();
    assert!(fence.check().is_err());
    assert!(coordinator.continuation_candidate(&record).is_ok());
    assert!(matches!(
        coordinator.inspect(request.key, 2).await.unwrap(),
        Evidence::Suspended
    ));
    store.close().await.unwrap();
    finish(f, coordinator).await;
}
#[tokio::test]
async fn authoritative_never_admitted_proof_is_distinct_from_an_ambiguous_marker_and_retains_history()
 {
    let f = Fixture::with_acceptance(false).await;
    let (coordinator, scope, native, record) = controlled(&f).await;
    assert!(matches!(record.evidence(), Evidence::Unknown(_)));
    *scope.stop_state.lock().unwrap() = ScopeState::NeverAdmitted;
    *native.cancel_state.lock().unwrap() = NativeState::NeverStarted;
    assert!(matches!(
        coordinator.stop(f.request.key.clone(), 1).await.unwrap(),
        Evidence::NeverStarted
    ));
    let stopped = f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].clone();
    assert_eq!(stopped.stage, OperationStage::ProvenUnstarted);
    assert!(stopped.stop_proof.is_some());
    let old = coordinator.remember(stopped.clone()).unwrap();
    let deferred = coordinator
        .reserve_admission(stopped.binding.clone())
        .unwrap();
    assert!(deferred.check().is_ok());
    assert!(old.check().is_err());
    assert!(matches!(
        coordinator.inspect(f.request.key.clone(), 1).await.unwrap(),
        Evidence::NeverStarted
    ));
    assert!(deferred.enter().is_err());
    let fresh = coordinator
        .reserve_admission(stopped.binding.clone())
        .unwrap();
    assert!(
        f.journal
            .admit(f.request.key.clone(), 1, scope.reference.clone())
            .await
            .is_err()
    );
    let mut next = scope.reference.clone();
    next.native_generation = "next-unadmitted-generation".into();
    next.instance = "new-scope".into();
    let admitted = f
        .journal
        .admit(f.request.key.clone(), 1, next)
        .await
        .unwrap();
    assert_eq!(admitted.stage, OperationStage::Admitting);
    assert_eq!(admitted.prior_attempts.len(), 1);
    assert_eq!(admitted.binding, record.binding);
    coordinator.remember(admitted).unwrap();
    fresh.enter().unwrap();
    assert!(fresh.enter().is_err());
    assert!(deferred.enter().is_err());
    coordinator.fence_admission(f.request.control()).unwrap();
    assert!(fresh.check().is_err());
    finish(f, coordinator).await;
}
