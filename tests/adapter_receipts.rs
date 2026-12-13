#[path = "support/receipt_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{
        journal::AdapterJournal, ledger::OperationStage, receipts::NativeTerminal,
        scope::ScopeState,
    },
    run_store::{CloseObserver, CommitFault, RunStore},
    runner::{
        Handle, Options, Runner,
        fakes::{FakeContexts, ManualClock},
        ports::*,
        records::*,
    },
};
use fixture::Fixture;
use std::{sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle};
struct RecordedPort(Arc<AdapterJournal>);
impl ExecutionPort for RecordedPort {
    fn start(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { Err("a new effect must never start in these receipt tests".into()) })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        let journal = self.0.clone();
        Box::pin(async move {
            control.validate()?;
            journal.evidence(control.key).await
        })
    }
    fn reattach(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { Err("completed work must not reattach".into()) })
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.inspect(control)
    }
}
fn spawn(f: &mut Fixture) -> (Handle, JoinHandle<Result<()>>, CloseObserver) {
    let store = f.store.take().unwrap();
    let closed = store.closed();
    let (handle, task) = Runner::spawn(
        store,
        Arc::new(RecordedPort(f.journal.clone())),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options::default(),
    )
    .unwrap();
    (handle, task, closed)
}
async fn completed(handle: &mut Handle) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = handle.status();
            assert!(s.problem.is_none(), "{:?}", s.problem);
            if s.ready && matches!(s.view.state.phase, Phase::Completed { .. }) {
                break;
            }
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
}
fn pending(record: &OperationStage) -> bool {
    matches!(
        record,
        OperationStage::Completed {
            acknowledged_revision: None,
            ..
        }
    )
}
async fn deliver_to_runner(f: &Fixture, handle: &Handle) -> Result<ReceiptAck> {
    let (events, mut receiver) = mpsc::channel(1);
    let journal = f.journal.clone();
    let key = f.request.key.clone();
    let epoch = f.request.epoch;
    let sending = tokio::spawn(async move { journal.deliver(key, epoch, events).await });
    let delivery = receiver.recv().await.unwrap();
    assert!(!sending.is_finished(), "queueing is not acknowledgement");
    let result = handle.observe(delivery.observation).await;
    let _ = delivery.acknowledgement.send(result);
    sending.await.unwrap()
}
#[tokio::test]
async fn completion_storage_faults_never_release_an_uncommitted_receipt() {
    for (fault, committed) in [
        (CommitFault::Before, false),
        (CommitFault::During, false),
        (CommitFault::AfterCommit, true),
    ] {
        let f = Fixture::new().await;
        f.journal
            .failure_injector()
            .next_transition("completion", fault);
        assert!(
            f.journal
                .complete(
                    f.request.key.clone(),
                    f.request.epoch,
                    f.completion.clone(),
                    f.proof.clone()
                )
                .await
                .is_err()
        );
        let snapshot = f.journal.snapshot().await.unwrap();
        assert_eq!(
            pending(&snapshot.operations[&f.request.key.operation].stage),
            committed
        );
        if !committed {
            let (events, _receiver) = mpsc::channel(1);
            assert!(
                f.journal
                    .deliver(f.request.key.clone(), f.request.epoch, events)
                    .await
                    .is_err()
            );
        }
        f.close().await;
    }
}
#[tokio::test]
async fn queueing_dropped_negative_or_unproven_acknowledgements_retain_the_receipt() {
    let f = Fixture::new().await;
    f.record_completion().await;
    for mode in 0..3 {
        let (events, mut receiver) = mpsc::channel(1);
        let journal = f.journal.clone();
        let key = f.request.key.clone();
        let epoch = f.request.epoch;
        let sending = tokio::spawn(async move { journal.deliver(key, epoch, events).await });
        let delivery = receiver.recv().await.unwrap();
        assert!(!sending.is_finished());
        assert!(pending(
            &f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage
        ));
        match mode {
            0 => drop(delivery.acknowledgement),
            1 => {
                let _ = delivery
                    .acknowledgement
                    .send(Err("runner could not commit".into()));
            }
            2 => {
                let _ = delivery.acknowledgement.send(Ok(ReceiptAck {
                    revision: f.store.as_ref().unwrap().view().state.revision,
                    duplicate: false,
                }));
            }
            _ => unreachable!(),
        }
        assert!(sending.await.unwrap().is_err());
        assert!(pending(
            &f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage
        ));
    }
    f.close().await;
}
#[tokio::test]
async fn proof_must_cover_the_same_scope_and_native_request_without_abort_or_active_work() {
    let f = Fixture::new().await;
    for field in 0..5 {
        let mut proof = f.proof.clone();
        let mut completion = f.completion.clone();
        match field {
            0 => proof.scope.state = ScopeState::Active,
            1 => {
                proof.terminal = NativeTerminal::AgentSettled {
                    request_reference: "prompt-1".into(),
                    aborted: true,
                }
            }
            2 => {
                proof.terminal = NativeTerminal::AgentSettled {
                    request_reference: "old-prompt".into(),
                    aborted: false,
                }
            }
            3 => proof.scope.scope.native_generation = "other-scope-generation".into(),
            4 => {
                completion = Completion::Agent {
                    outcome: "undeclared".into(),
                }
            }
            _ => unreachable!(),
        }
        assert!(
            f.journal
                .complete(f.request.key.clone(), f.request.epoch, completion, proof)
                .await
                .is_err()
        );
        assert_eq!(
            f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
            OperationStage::Running
        );
    }
    f.record_completion().await;
    let different = Completion::Agent {
        outcome: "other".into(),
    };
    assert!(
        f.journal
            .complete(
                f.request.key.clone(),
                f.request.epoch,
                different,
                f.proof.clone()
            )
            .await
            .is_err()
    );
    f.close().await;
}
#[tokio::test]
async fn committed_receipt_redelivery_is_a_duplicate_not_another_route_or_effect() {
    let mut f = Fixture::new().await;
    f.record_completion().await;
    let (mut handle, task, closed) = spawn(&mut f);
    completed(&mut handle).await;
    let before = handle.status().view.state.clone();
    assert_eq!(before.counters.len(), 1);
    assert_eq!(before.counters[0].count, 1);
    let ack = deliver_to_runner(&f, &handle).await.unwrap();
    assert!(ack.duplicate);
    let snapshot = f.journal.snapshot().await.unwrap();
    assert!(matches!(
        snapshot.operations[&f.request.key.operation].stage,
        OperationStage::Completed {
            acknowledged_revision: Some(_),
            ..
        }
    ));
    let (events, _receiver) = mpsc::channel(1);
    assert!(
        f.journal
            .deliver(f.request.key.clone(), f.request.epoch, events)
            .await
            .unwrap()
            .duplicate
    );
    assert_eq!(handle.status().view.state, before);
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    f.close().await;
}
#[tokio::test]
async fn unacknowledged_completion_survives_journal_worker_replacement() {
    let f = Fixture::new().await;
    f.record_completion().await;
    let Fixture {
        root,
        store,
        journal,
        request,
        launch,
        completion,
        proof,
    } = f;
    match Arc::try_unwrap(journal) {
        Ok(j) => j.close().await.unwrap(),
        Err(_) => panic!("unexpected journal owner"),
    }
    let journal = Arc::new(
        AdapterJournal::open(root.path(), &request.key.run, "project", "environment")
            .await
            .unwrap(),
    );
    assert!(pending(
        &journal.snapshot().await.unwrap().operations[&request.key.operation].stage
    ));
    assert_eq!(
        journal.evidence(request.key.clone()).await.unwrap(),
        Evidence::Completed(completion.clone())
    );
    let mut f = Fixture {
        root,
        store,
        journal,
        request,
        launch,
        completion,
        proof,
    };
    let (mut handle, task, closed) = spawn(&mut f);
    completed(&mut handle).await;
    assert!(deliver_to_runner(&f, &handle).await.unwrap().duplicate);
    assert_eq!(handle.status().view.state.counters[0].count, 1);
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    f.close().await;
}

#[tokio::test]
async fn journal_ack_failures_replay_only_until_the_acknowledgement_itself_commits() {
    for (fault, acknowledged) in [
        (CommitFault::Before, false),
        (CommitFault::During, false),
        (CommitFault::AfterCommit, true),
    ] {
        let mut f = Fixture::new().await;
        f.record_completion().await;
        let (mut handle, task, closed) = spawn(&mut f);
        completed(&mut handle).await;
        let before = handle.status().view.state.clone();
        f.journal
            .failure_injector()
            .next_transition("acknowledge", fault);
        assert!(deliver_to_runner(&f, &handle).await.is_err());
        assert_eq!(
            !pending(
                &f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage
            ),
            acknowledged
        );
        if acknowledged {
            let (events, _receiver) = mpsc::channel(1);
            assert!(
                f.journal
                    .deliver(f.request.key.clone(), f.request.epoch, events)
                    .await
                    .unwrap()
                    .duplicate
            );
        } else {
            assert!(deliver_to_runner(&f, &handle).await.unwrap().duplicate);
        }
        assert_eq!(handle.status().view.state, before);
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        closed.wait().await.unwrap();
        f.close().await;
    }
}
#[tokio::test]
async fn runner_completion_commit_faults_keep_native_receipts_replayable_after_replacement() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut f = Fixture::new().await;
        f.record_completion().await;
        f.store
            .as_ref()
            .unwrap()
            .failure_injector()
            .next_transition("completion", fault);
        let (mut handle, task, closed) = spawn(&mut f);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if handle.status().problem.is_some() {
                    break;
                }
                handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        assert!(pending(
            &f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage
        ));
        assert!(handle.shutdown().await.is_err());
        assert!(task.await.unwrap().is_err());
        closed.wait().await.unwrap();
        drop(handle);
        let store = RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
            .await
            .unwrap();
        f.request.epoch = store.view().state.epoch;
        f.journal
            .claim(f.request.clone(), f.launch.clone())
            .await
            .unwrap();
        f.store = Some(store);
        let (mut handle, task, closed) = spawn(&mut f);
        completed(&mut handle).await;
        assert_eq!(handle.status().view.state.counters[0].count, 1);
        assert!(deliver_to_runner(&f, &handle).await.unwrap().duplicate);
        handle.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        closed.wait().await.unwrap();
        f.close().await;
    }
}
