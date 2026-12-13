use agentic_delivery_manager::runner::{fakes::*, ports::*, records::*};
use std::time::Duration;
use tokio::sync::mpsc;
fn request() -> DispatchRequest {
    DispatchRequest {
        key: OperationKey {
            run: RunId::new("run").unwrap(),
            operation: OperationId::new("operation-3").unwrap(),
        },
        visit: VisitId::new("visit-2").unwrap(),
        epoch: 1,
        node: "command".into(),
        context: VisitContext {
            proposal: ProposalId::new("p").unwrap(),
            task: None,
        },
        lineage: vec![],
        kind: RequestKind::Command {
            argv: vec!["NEVER_EXECUTED".into()],
        },
    }
}
#[tokio::test]
async fn fake_evidence_survives_controllers_and_never_guesses_from_lost_evidence() {
    let fake = FakeExecutor::default();
    let req = request();
    assert!(matches!(
        fake.inspect(req.control()).await.unwrap(),
        Evidence::Unknown(_)
    ));
    fake.register_run(req.key.run.clone());
    assert_eq!(
        fake.inspect(req.control()).await.unwrap(),
        Evidence::NeverStarted
    );
    let (events, receiver) = mpsc::channel(1);
    assert_eq!(
        fake.start(req.clone(), events).await.unwrap(),
        Evidence::Running
    );
    assert!(fake.start(req.clone(), mpsc::channel(1).0).await.is_err());
    drop(receiver);
    let replacement = fake.clone();
    assert_eq!(
        replacement.suspend(req.control()).await.unwrap(),
        Evidence::Suspended
    );
    let mut resumed = req.clone();
    resumed.epoch = 2;
    let (events, mut receiver) = mpsc::channel(1);
    assert_eq!(
        replacement.reattach(resumed.clone(), events).await.unwrap(),
        Evidence::Running
    );
    let done = Completion::Command { exit: Some(7) };
    let completing = tokio::spawn({
        let replacement = replacement.clone();
        let key = req.key.clone();
        let done = done.clone();
        async move { replacement.complete(&key, done).await }
    });
    let delivery = receiver.recv().await.unwrap();
    assert_eq!(delivery.observation.epoch, 2);
    assert!(
        !completing.is_finished(),
        "queueing is not a durable acknowledgement"
    );
    delivery
        .acknowledgement
        .send(Ok(ReceiptAck {
            revision: 2,
            duplicate: false,
        }))
        .unwrap();
    assert_eq!(completing.await.unwrap().unwrap().revision, 2);
    assert_eq!(
        fake.inspect(resumed.control()).await.unwrap(),
        Evidence::Completed(done)
    );
    assert_eq!(fake.starts().len(), 1);
    assert_eq!(fake.reattachments().len(), 1);
    assert!(matches!(
        FakeExecutor::default()
            .inspect(req.control())
            .await
            .unwrap(),
        Evidence::Unknown(_)
    ));
}
#[tokio::test]
async fn fake_reattachment_rejects_changed_payload_lineage_context_and_old_epochs() {
    let fake = FakeExecutor::default();
    let original = request();
    fake.start(original.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    for field in 0..4 {
        let mut changed = original.clone();
        changed.epoch = 2;
        match field {
            0 => changed.node = "different".into(),
            1 => changed.context.task = Some(TaskId::new("different").unwrap()),
            2 => changed.lineage.push(Branch {
                fork: "fork".into(),
                entry: "other".into(),
            }),
            _ => {
                changed.kind = RequestKind::Command {
                    argv: vec!["CHANGED".into()],
                }
            }
        }
        assert!(fake.reattach(changed, mpsc::channel(1).0).await.is_err());
    }
    assert!(fake.reattachments().is_empty());
    let mut valid = original.clone();
    valid.epoch = 2;
    fake.reattach(valid, mpsc::channel(1).0).await.unwrap();
    assert!(fake.reattach(original, mpsc::channel(1).0).await.is_err());
    assert_eq!(fake.starts().len(), 1);
}

#[tokio::test]
async fn fake_owned_controls_keep_their_original_epoch_and_attempt() {
    let fake = FakeExecutor::default();
    let req = request();
    fake.start(req.clone(), mpsc::channel(1).0).await.unwrap();
    let old_stop = fake.suspend(req.control());
    let old_inspect = fake.inspect(req.control());
    fake.reattach(req.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    assert!(old_stop.await.is_err());
    assert!(old_inspect.await.is_err());
    assert!(fake.suspensions().is_empty());
    let old_stop = fake.suspend(req.control());
    let mut next = req.clone();
    next.epoch = 2;
    fake.reattach(next.clone(), mpsc::channel(1).0)
        .await
        .unwrap();
    assert!(old_stop.await.is_err());
    assert!(fake.suspend(req.control()).await.is_err());
    assert!(fake.inspections().len() <= 1);
    assert_eq!(
        fake.inspect(next.control()).await.unwrap(),
        Evidence::Running
    );
    assert!(fake.suspensions().is_empty());
}
#[test]
fn contexts_are_branch_local_and_clock_is_explicitly_controlled() {
    let contexts = FakeContexts::default();
    let clock = ManualClock::default();
    let lineage = vec![Branch {
        fork: "fork".into(),
        entry: "left".into(),
    }];
    let base = TaskActivation {
        run: RunId::new("run").unwrap(),
        token: TokenId::new("token-1").unwrap(),
        node: "dev".into(),
        inherited: VisitContext {
            proposal: ProposalId::new("p").unwrap(),
            task: None,
        },
        lineage: vec![],
    };
    contexts.bind(
        "dev",
        lineage.clone(),
        Some(TaskId::new("left-task").unwrap()),
    );
    assert_eq!(contexts.task(&base).unwrap(), None);
    let left = TaskActivation { lineage, ..base };
    assert_eq!(contexts.task(&left).unwrap().unwrap().as_str(), "left-task");
    clock.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(clock.now(), Duration::from_secs(10));
}
#[tokio::test]
async fn disconnected_completion_remains_inspectable_and_cancellation_can_be_delayed() {
    let fake = FakeExecutor::default();
    let req = request();
    let (events, receiver) = mpsc::channel(1);
    fake.start(req.clone(), events).await.unwrap();
    drop(receiver);
    fake.delay_cancellation(true);
    assert_eq!(
        fake.suspend(req.control()).await.unwrap(),
        Evidence::Running
    );
    let done = Completion::Command { exit: None };
    assert!(fake.complete(&req.key, done.clone()).await.is_err());
    assert_eq!(
        fake.inspect(req.control()).await.unwrap(),
        Evidence::Completed(done)
    );
}
