#[allow(dead_code)]
#[path = "support/receipt_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::ledger::OperationStage,
    run_store::{CommitFault, RunStore},
    runner::{
        Handle, Options, Runner,
        fakes::{FakeContexts, ManualClock},
        ports::*,
        records::*,
    },
};
use fixture::Fixture;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
struct Completed(Arc<agentic_delivery_manager::adapters::journal::AdapterJournal>);
impl ExecutionPort for Completed {
    fn start(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { panic!("fault recovery must not repeat business admission") })
    }
    fn reattach(&self, _: DispatchRequest, _: mpsc::Sender<Delivery>) -> PortFuture<'_, Evidence> {
        Box::pin(async { panic!("a retained receipt must not reactivate business work") })
    }
    fn inspect(&self, control: ExecutionControl) -> ControlFuture {
        let journal = self.0.clone();
        Box::pin(async move {
            control.validate()?;
            journal.evidence(control.key).await
        })
    }
    fn suspend(&self, control: ExecutionControl) -> ControlFuture {
        self.inspect(control)
    }
}
async fn wait(handle: &mut Handle, problem: bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = handle.status();
            if problem && status.problem.is_some()
                || !problem
                    && status.ready
                    && matches!(status.view.state.phase, Phase::Completed { .. })
            {
                break;
            }
            assert!(problem || status.problem.is_none(), "{:?}", status.problem);
            handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
}
async fn deliver(f: &Fixture, handle: &Handle) -> Result<ReceiptAck> {
    let (journal, key, epoch) = (f.journal.clone(), f.request.key.clone(), f.request.epoch);
    let (events, mut receiver) = mpsc::channel(1);
    let task = tokio::spawn(async move { journal.deliver(key, epoch, events).await });
    let delivery = receiver.recv().await.unwrap();
    let _ = delivery
        .acknowledgement
        .send(handle.observe(delivery.observation).await);
    task.await.unwrap()
}
#[tokio::test]
async fn all_twenty_seven_native_runner_and_ack_commit_fault_combinations_preserve_one_receipt() {
    for native in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        for runner in [
            CommitFault::Before,
            CommitFault::During,
            CommitFault::AfterCommit,
        ] {
            for acknowledgement in [
                CommitFault::Before,
                CommitFault::During,
                CommitFault::AfterCommit,
            ] {
                let mut f = Fixture::new().await;
                f.journal
                    .failure_injector()
                    .next_transition("completion", native);
                assert!(
                    f.journal
                        .complete(
                            f.request.key.clone(),
                            1,
                            f.completion.clone(),
                            f.proof.clone()
                        )
                        .await
                        .is_err()
                );
                let saved = matches!(
                    f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
                    OperationStage::Completed { .. }
                );
                assert_eq!(saved, matches!(native, CommitFault::AfterCommit));
                if !saved {
                    let (events, _receiver) = mpsc::channel(1);
                    assert!(
                        f.journal
                            .deliver(f.request.key.clone(), 1, events)
                            .await
                            .is_err()
                    );
                    f.record_completion().await;
                }
                let store = f.store.take().unwrap();
                store
                    .failure_injector()
                    .next_transition("completion", runner);
                let closed = store.closed();
                let (mut handle, task) = Runner::spawn(
                    store,
                    Arc::new(Completed(f.journal.clone())),
                    Arc::new(FakeContexts::default()),
                    Arc::new(ManualClock::default()),
                    Options::default(),
                )
                .unwrap();
                wait(&mut handle, true).await;
                assert!(handle.shutdown().await.is_err());
                assert!(task.await.unwrap().is_err());
                closed.wait().await.unwrap();
                drop(handle);
                let store =
                    RunStore::open(f.root.path(), &f.request.key.run, "project", "environment")
                        .await
                        .unwrap();
                f.request.epoch = store.view().state.epoch;
                f.journal
                    .claim(f.request.clone(), f.launch.clone())
                    .await
                    .unwrap();
                let closed = store.closed();
                let (mut handle, task) = Runner::spawn(
                    store,
                    Arc::new(Completed(f.journal.clone())),
                    Arc::new(FakeContexts::default()),
                    Arc::new(ManualClock::default()),
                    Options::default(),
                )
                .unwrap();
                wait(&mut handle, false).await;
                let before = handle.status().view.state;
                assert_eq!(before.counters[0].count, 1);
                f.journal
                    .failure_injector()
                    .next_transition("acknowledge", acknowledgement);
                assert!(deliver(&f, &handle).await.is_err());
                let acked = matches!(
                    f.journal.snapshot().await.unwrap().operations[&f.request.key.operation].stage,
                    OperationStage::Completed {
                        acknowledged_revision: Some(_),
                        ..
                    }
                );
                assert_eq!(acked, matches!(acknowledgement, CommitFault::AfterCommit));
                if acked {
                    let (events, _receiver) = mpsc::channel(1);
                    assert!(
                        f.journal
                            .deliver(f.request.key.clone(), f.request.epoch, events)
                            .await
                            .unwrap()
                            .duplicate
                    );
                } else {
                    assert!(deliver(&f, &handle).await.unwrap().duplicate);
                }
                assert_eq!(handle.status().view.state, before);
                handle.shutdown().await.unwrap();
                task.await.unwrap().unwrap();
                closed.wait().await.unwrap();
                f.close().await;
            }
        }
    }
}
