use agentic_delivery_manager::{
    adapters::service::*,
    runner::{fakes::FakeExecutor, ports::*, records::*},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};
fn request(index: usize) -> DispatchRequest {
    DispatchRequest {
        key: OperationKey {
            run: RunId::new("run").unwrap(),
            operation: OperationId::new(format!("op-{index}")).unwrap(),
        },
        visit: VisitId::new(format!("visit-{index}")).unwrap(),
        epoch: 1,
        node: "command".into(),
        context: VisitContext {
            proposal: ProposalId::new("proposal").unwrap(),
            task: None,
        },
        lineage: vec![],
        kind: RequestKind::Command {
            argv: vec!["NEVER_EXECUTED".into()],
        },
    }
}
#[derive(Clone)]
struct Gate(watch::Sender<bool>);
impl Default for Gate {
    fn default() -> Self {
        Self(watch::channel(true).0)
    }
}
impl Gate {
    fn close(&self) {
        self.0.send_replace(false);
    }
    fn open(&self) {
        self.0.send_replace(true);
    }
    async fn wait(&self) {
        self.0.subscribe().wait_for(|open| *open).await.unwrap();
    }
}
#[derive(Clone, Default)]
struct Gated {
    fake: FakeExecutor,
    start: Gate,
    inspect: Gate,
    reattach: Gate,
    uncertain_stop: Arc<AtomicBool>,
    controls: Arc<AtomicUsize>,
}
impl ExecutionPort for Gated {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            let result = self.fake.start(request, events).await?;
            self.start.wait().await;
            Ok(result)
        })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        self.controls.fetch_add(1, Ordering::SeqCst);
        let bound = self.fake.inspect(control);
        let gate = self.inspect.clone();
        Box::pin(async move {
            let result = bound.await?;
            gate.wait().await;
            Ok(result)
        })
    }
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async move {
            let result = self.fake.reattach(request, events).await?;
            self.reattach.wait().await;
            Ok(result)
        })
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.controls.fetch_add(1, Ordering::SeqCst);
        let bound = self.fake.suspend(control);
        let uncertain = self.uncertain_stop.clone();
        Box::pin(async move {
            if uncertain.load(Ordering::SeqCst) {
                Ok(Evidence::Unknown("backend cannot prove stop".into()))
            } else {
                bound.await
            }
        })
    }
}
async fn until(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !check() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_start_inspect_and_reattach_clients_do_not_own_backend_stop_authority() {
    for kind in 0..3 {
        let backend = Gated::default();
        backend.fake.register_run(RunId::new("run").unwrap());
        let req = request(1);
        let (port, owner) =
            ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
        let (events, _receiver) = mpsc::channel(1);
        if kind != 0 {
            port.start(req.clone(), events.clone()).await.unwrap();
        }
        match kind {
            0 => backend.start.close(),
            1 => backend.inspect.close(),
            _ => backend.reattach.close(),
        }
        let client = port.clone();
        let mut next = req.clone();
        if kind == 2 {
            next.epoch = 2;
        }
        let current_control = next.control();
        let job = tokio::spawn(async move {
            match kind {
                0 => client.start(next, events).await,
                1 => client.inspect(next.control()).await,
                _ => client.reattach(next, events).await,
            }
        });
        until(|| match kind {
            0 => !backend.fake.starts().is_empty(),
            1 => !backend.fake.inspections().is_empty(),
            _ => !backend.fake.reattachments().is_empty(),
        })
        .await;
        assert!(!job.is_finished());
        job.abort();
        let _ = job.await;
        assert!(
            port.stats().unwrap().owned_jobs > 0,
            "backend work remains independently owned"
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(500), port.suspend(current_control))
                .await
                .unwrap()
                .unwrap(),
            Evidence::Suspended
        );
        assert_eq!(backend.fake.suspensions(), vec![req.key]);
        assert!(owner.close().await.unwrap().uncertain.is_empty());
        until(|| port.stats().unwrap().owned_jobs == 0).await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_capacity_is_reserved_while_normal_calls_are_saturated() {
    let backend = Gated::default();
    backend.start.close();
    let req = request(1);
    let options = ServiceOptions {
        max_calls: 1,
        max_operations: 1,
        ..ServiceOptions::default()
    };
    let (port, owner) = ServicePort::spawn(Arc::new(backend.clone()), options).unwrap();
    let clone = port.clone();
    let r = req.clone();
    let job = tokio::spawn(async move { clone.start(r, mpsc::channel(1).0).await });
    until(|| !backend.fake.starts().is_empty()).await;
    assert!(port.inspect(req.control()).await.is_err());
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(500), port.suspend(req.control()))
            .await
            .unwrap()
            .unwrap(),
        Evidence::Suspended
    );
    backend.start.open();
    assert!(job.await.unwrap().is_err());
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn a_pre_stop_unpolled_start_cannot_run_after_the_stop_barrier() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    let (events, _receiver) = mpsc::channel(1);
    let pending = port.start(req.clone(), events);
    let _ = port.suspend(req.control()).await;
    assert!(pending.await.is_err());
    assert!(backend.fake.starts().is_empty());
    backend.fake.register_run(req.key.run.clone());
    assert_eq!(
        port.inspect(req.control()).await.unwrap(),
        Evidence::NeverStarted
    );
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn native_capacity_and_identity_retention_are_bounded_without_starting_extra_effects() {
    let backend = Gated::default();
    let options = ServiceOptions {
        max_operations: 1,
        max_records: 2,
        ..ServiceOptions::default()
    };
    let (port, owner) = ServicePort::spawn(Arc::new(backend.clone()), options).unwrap();
    let first = request(1);
    let second = request(2);
    assert_eq!(
        port.start(first.clone(), mpsc::channel(1).0).await.unwrap(),
        Evidence::Running
    );
    assert!(
        port.start(second.clone(), mpsc::channel(1).0)
            .await
            .is_err()
    );
    assert_eq!(backend.fake.starts().len(), 1);
    assert_eq!(port.stats().unwrap().active_operations, 1);
    port.suspend(first.control()).await.unwrap();
    port.start(second.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    port.suspend(second.control()).await.unwrap();
    assert!(port.start(request(3), mpsc::channel(1).0).await.is_err());
    assert_eq!(backend.fake.starts().len(), 2);
    assert_eq!(port.stats().unwrap().known_operations, 2);
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn session_budget_counts_idle_reuse_and_does_not_evict_or_admit_a_new_session() {
    use agentic_delivery_manager::model::SessionPolicy;
    let backend = Gated::default();
    let options = ServiceOptions {
        max_sessions: 1,
        ..ServiceOptions::default()
    };
    let (port, owner) = ServicePort::spawn(Arc::new(backend.clone()), options).unwrap();
    let mut first = request(1);
    first.kind = RequestKind::Agent {
        agent: "a".into(),
        harness: "fixture".into(),
        instructions: "Do the task".into(),
        outcomes: vec!["done".into()],
        skills: Default::default(),
        policy: SessionPolicy::Fresh,
        session: SessionId::new("first-session").unwrap(),
    };
    port.start(first.clone(), mpsc::channel(1).0).await.unwrap();
    port.suspend(first.control()).await.unwrap();
    assert_eq!(port.stats().unwrap().known_sessions, 1);
    let mut second = request(2);
    second.kind = first.kind.clone();
    if let RequestKind::Agent { session, .. } = &mut second.kind {
        *session = SessionId::new("second-session").unwrap();
    }
    assert!(
        port.start(second.clone(), mpsc::channel(1).0)
            .await
            .unwrap_err()
            .contains("session capacity")
    );
    assert_eq!(backend.fake.starts().len(), 1);
    second.kind = first.kind;
    port.start(second.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    assert_eq!(port.stats().unwrap().known_sessions, 1);
    port.suspend(second.control()).await.unwrap();
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}

#[tokio::test]
async fn delivery_bridge_preserves_the_original_acknowledgement_boundary() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    let (events, mut receiver) = mpsc::channel(1);
    port.start(req.clone(), events).await.unwrap();
    let fake = backend.fake.clone();
    let key = req.key.clone();
    let completed = tokio::spawn(async move {
        fake.complete(&key, Completion::Command { exit: Some(0) })
            .await
    });
    let delivery = receiver.recv().await.unwrap();
    assert_eq!(delivery.observation.key, req.key);
    assert!(!completed.is_finished());
    delivery
        .acknowledgement
        .send(Err("storage not confirmed".into()))
        .unwrap();
    assert!(completed.await.unwrap().is_err());
    assert_eq!(
        backend.fake.inspect(req.control()).await.unwrap(),
        Evidence::Completed(Completion::Command { exit: Some(0) })
    );
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn full_completion_channel_cannot_block_original_key_stop_or_drop_a_receipt_ack() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    let (events, receiver) = mpsc::channel(1);
    let (acknowledgement, _unused) = tokio::sync::oneshot::channel();
    events
        .send(Delivery {
            observation: Observation {
                key: request(99).key,
                visit: request(99).visit,
                epoch: 1,
                completion: Completion::Command { exit: Some(0) },
            },
            acknowledgement,
        })
        .await
        .unwrap();
    port.start(req.clone(), events).await.unwrap();
    let fake = backend.fake.clone();
    let key = req.key.clone();
    let completing = tokio::spawn(async move {
        fake.complete(&key, Completion::Command { exit: Some(0) })
            .await
    });
    until(|| port.stats().unwrap().active_operations == 0).await;
    assert!(!completing.is_finished());
    assert!(matches!(
        tokio::time::timeout(Duration::from_millis(200), port.suspend(req.control()))
            .await
            .unwrap()
            .unwrap(),
        Evidence::Completed(_)
    ));
    drop(receiver);
    assert!(completing.await.unwrap().is_err());
    assert!(matches!(
        backend.fake.inspect(req.control()).await.unwrap(),
        Evidence::Completed(_)
    ));
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}

#[tokio::test]
async fn synchronous_admission_tickets_fence_deferred_old_start_futures() {
    struct TicketBackend {
        ticket: std::sync::Mutex<Option<Arc<AtomicBool>>>,
        gate: watch::Sender<bool>,
        effects: std::sync::atomic::AtomicUsize,
    }
    impl ExecutionPort for TicketBackend {
        fn start(
            &self,
            _request: DispatchRequest,
            _events: mpsc::Sender<Delivery>,
        ) -> PortFuture<'_, Evidence> {
            // Deliberately synchronous: a stop can always find this reservation,
            // even if the async body has not yet reached its metadata await.
            let ticket = Arc::new(AtomicBool::new(false));
            *self.ticket.lock().unwrap() = Some(ticket.clone());
            Box::pin(async move {
                let mut gate = self.gate.subscribe();
                gate.wait_for(|open| *open)
                    .await
                    .map_err(|e| e.to_string())?;
                if ticket.load(Ordering::SeqCst) {
                    return Ok(Evidence::NeverStarted);
                }
                self.effects.fetch_add(1, Ordering::SeqCst);
                Ok(Evidence::Running)
            })
        }
        fn inspect(&self, _control: ExecutionControl) -> ControlFuture {
            Box::pin(async { Ok(Evidence::NeverStarted) })
        }
        fn reattach(
            &self,
            _request: DispatchRequest,
            _events: mpsc::Sender<Delivery>,
        ) -> PortFuture<'_, Evidence> {
            Box::pin(async { Err("test backend is not resumable".into()) })
        }
        fn suspend(&self, _control: ExecutionControl) -> ControlFuture {
            if let Some(ticket) = self.ticket.lock().unwrap().as_ref() {
                ticket.store(true, Ordering::SeqCst);
            }
            Box::pin(async { Ok(Evidence::NeverStarted) })
        }
    }
    let backend = Arc::new(TicketBackend {
        ticket: std::sync::Mutex::new(None),
        gate: watch::channel(false).0,
        effects: std::sync::atomic::AtomicUsize::new(0),
    });
    let (port, owner) = ServicePort::spawn(backend.clone(), ServiceOptions::default()).unwrap();
    let req = request(1);
    let (events, _receiver) = mpsc::channel(1);
    let copy = port.clone();
    let request = req.clone();
    let started = tokio::spawn(async move { copy.start(request, events).await });
    until(|| backend.ticket.lock().unwrap().is_some()).await;
    assert!(matches!(
        port.suspend(req.control()).await.unwrap(),
        Evidence::NeverStarted
    ));
    backend.gate.send_replace(true);
    assert!(started.await.unwrap().is_err());
    assert_eq!(backend.effects.load(Ordering::SeqCst), 0);
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}

#[tokio::test]
async fn shutdown_uses_one_grace_and_reports_unproven_backend_state_honestly() {
    let backend = Gated::default();
    backend.start.close();
    backend.uncertain_stop.store(true, Ordering::SeqCst);
    let req = request(1);
    let options = ServiceOptions {
        shutdown_grace: Duration::from_millis(30),
        ..ServiceOptions::default()
    };
    let (port, owner) = ServicePort::spawn(Arc::new(backend.clone()), options).unwrap();
    let clone = port.clone();
    let next = req.clone();
    let job = tokio::spawn(async move { clone.start(next, mpsc::channel(1).0).await });
    until(|| !backend.fake.starts().is_empty()).await;
    let report = tokio::time::timeout(Duration::from_secs(1), owner.close())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.uncertain, vec![req.key.clone()]);
    assert!(port.stats().unwrap().closing);
    assert_eq!(
        backend.fake.inspect(req.control()).await.unwrap(),
        Evidence::Running
    );
    assert!(job.await.unwrap().is_err());
    until(|| port.stats().unwrap().owned_jobs == 0).await;
}
#[tokio::test]
async fn dropping_the_owner_requests_bounded_cleanup_and_refuses_new_work() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    port.start(req.clone(), mpsc::channel(1).0).await.unwrap();
    drop(owner);
    assert!(port.start(request(2), mpsc::channel(1).0).await.is_err());
    until(|| backend.fake.suspensions().contains(&req.key)).await;
    until(|| port.stats().unwrap().owned_jobs == 0).await;
}
#[tokio::test]
async fn deferred_controls_and_reattachments_cannot_cross_a_new_service_generation() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    port.start(req.clone(), mpsc::channel(1).0).await.unwrap();
    port.suspend(req.control()).await.unwrap();
    let delayed_stop = port.suspend(req.control());
    let delayed_inspect = port.inspect(req.control());
    port.reattach(req.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    let stops = backend.fake.suspensions().len();
    assert!(delayed_stop.await.is_err());
    assert!(delayed_inspect.await.is_err());
    assert_eq!(backend.fake.suspensions().len(), stops);
    assert_eq!(
        port.inspect(req.control()).await.unwrap(),
        Evidence::Running
    );
    // A reattachment constructed before a later stop is not explicit permission
    // to reopen that stop's barrier, even when it is polled only afterwards.
    let delayed_reattach = port.reattach(req.clone(), mpsc::channel(1).0);
    port.suspend(req.control()).await.unwrap();
    assert!(delayed_reattach.await.is_err());
    assert_eq!(backend.fake.reattachments().len(), 1);
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn stale_controller_controls_fail_before_backend_construction_not_only_after_effects() {
    let backend = Gated::default();
    let req = request(1);
    let (port, owner) =
        ServicePort::spawn(Arc::new(backend.clone()), ServiceOptions::default()).unwrap();
    port.start(req.clone(), mpsc::channel(1).0).await.unwrap();
    let mut next = req.clone();
    next.epoch = 2;
    port.reattach(next.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    let constructors = backend.controls.load(Ordering::SeqCst);
    assert!(
        port.suspend(req.control())
            .await
            .unwrap_err()
            .contains("epoch")
    );
    assert!(
        port.inspect(req.control())
            .await
            .unwrap_err()
            .contains("epoch")
    );
    let mut zero = next.control();
    zero.epoch = 0;
    assert!(port.suspend(zero).await.is_err());
    assert_eq!(backend.controls.load(Ordering::SeqCst), constructors);
    assert!(backend.fake.suspensions().is_empty());
    assert_eq!(
        port.inspect(next.control()).await.unwrap(),
        Evidence::Running
    );
    assert!(owner.close().await.unwrap().uncertain.is_empty());
}
#[tokio::test]
async fn invalid_service_bounds_are_refused_before_backend_calls() {
    let backend = Gated::default();
    for options in [
        ServiceOptions {
            max_calls: 0,
            ..ServiceOptions::default()
        },
        ServiceOptions {
            max_records: 1,
            ..ServiceOptions::default()
        },
        ServiceOptions {
            shutdown_grace: Duration::ZERO,
            ..ServiceOptions::default()
        },
    ] {
        assert!(ServicePort::spawn(Arc::new(backend.clone()), options).is_err());
    }
    assert!(backend.fake.starts().is_empty());
}
