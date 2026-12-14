use agentic_delivery_manager::{
    adapters::human::*,
    load_factory,
    model::*,
    run_store::{CloseObserver, CommitFault, FailureInjector, RunStore},
    runner::{fakes::*, ports::*, records::*, *},
};
use std::{path::Path, sync::Arc, time::Duration};
struct Test {
    root: tempfile::TempDir,
    header: FrozenRun,
    handle: Handle,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
    fake: FakeExecutor,
    clock: ManualClock,
    closed: CloseObserver,
    faults: FailureInjector,
}
fn workflow(parallel: bool, count_wait: bool) -> Workflow {
    let mut nodes = vec![
        Node::Human {
            id: "review".into(),
            question: "Explicit operator decision".into(),
            choices: [
                ("approve".into(), "Approve".into()),
                ("revise".into(), "Revise".into()),
            ]
            .into(),
            context: Context::Proposal,
        },
        Node::Terminal {
            id: "done".into(),
            label: "Done".into(),
            result: TerminalResult::Succeeded,
        },
    ];
    let mut routes = vec![
        Route {
            source: "review".into(),
            outcome: "approve".into(),
            target: if parallel { "joined" } else { "done" }.into(),
            max_traversals: Some(1),
            limit_scope: Some(Context::Proposal),
            on_limit: None,
        },
        Route {
            source: "review".into(),
            outcome: "revise".into(),
            target: "review".into(),
            max_traversals: Some(3),
            limit_scope: Some(Context::Proposal),
            on_limit: None,
        },
    ];
    if parallel {
        nodes.extend([
            Node::Fork {
                id: "fork".into(),
                branches: vec!["review".into(), "work".into()],
                join: "joined".into(),
            },
            Node::Command {
                id: "work".into(),
                argv: vec!["NEVER_EXECUTED".into()],
                context: Context::Proposal,
            },
            Node::Join {
                id: "joined".into(),
                fork: "fork".into(),
                next: "done".into(),
            },
        ]);
        for outcome in ["exited_zero", "exited_nonzero", "launch_error"] {
            routes.push(Route {
                source: "work".into(),
                outcome: outcome.into(),
                target: "joined".into(),
                max_traversals: Some(1),
                limit_scope: Some(Context::Proposal),
                on_limit: None,
            });
        }
    }
    Workflow {
        id: "gateway".into(),
        entry: if parallel { "fork" } else { "review" }.into(),
        nodes,
        routes,
        max_runtime_seconds: Some(10),
        count_human_wait: count_wait,
        on_runtime_limit: None,
        triggers: vec![],
        backlog: None,
    }
}
impl Test {
    async fn new(parallel: bool, count_wait: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        factory.workflows.clear();
        factory.workflows.insert(
            "gateway".into(),
            SourcedWorkflow {
                source: "gateway fixture".into(),
                graph: workflow(parallel, count_wait),
            },
        );
        let header = FrozenRun::new(
            factory,
            "gateway",
            RunId::new("gateway").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let store = RunStore::create(root.path(), header.clone()).await.unwrap();
        let closed = store.closed();
        let faults = store.failure_injector();
        let fake = FakeExecutor::default();
        fake.register_run(header.run.clone());
        let clock = ManualClock::default();
        let (handle, task) = Self::spawn(store, fake.clone(), clock.clone());
        let mut world = Self {
            root,
            header,
            handle,
            task: Some(task),
            fake,
            clock,
            closed,
            faults,
        };
        world.question().await;
        world
    }
    fn spawn(
        store: RunStore,
        fake: FakeExecutor,
        clock: ManualClock,
    ) -> (Handle, tokio::task::JoinHandle<Result<()>>) {
        Runner::spawn(
            store,
            Arc::new(fake),
            Arc::new(FakeContexts::default()),
            Arc::new(clock),
            Options {
                checkpoint_interval: Duration::from_secs(3600),
                ..Options::default()
            },
        )
        .unwrap()
    }
    fn gateway(&self) -> HumanGateway {
        HumanGateway::new(self.handle.clone())
    }
    async fn question(&mut self) -> PendingQuestion {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let pending = self.gateway().pending();
                assert!(pending.problem.is_none(), "{:?}", pending.problem);
                if pending.controller_ready
                    && let Some(question) = pending.questions.into_iter().next()
                {
                    break question;
                }
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap()
    }
    async fn completed(&mut self) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let status = self.handle.status();
                assert!(status.problem.is_none(), "{:?}", status.problem);
                if status.ready && matches!(status.view.state.phase, Phase::Completed { .. }) {
                    break;
                }
                self.handle.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
    }
    async fn restart(&mut self, unclean: bool) {
        let result = self.handle.shutdown().await;
        let task = self.task.take().unwrap().await.unwrap();
        assert_eq!(result.is_err(), unclean);
        assert_eq!(task.is_err(), unclean);
        self.closed.clone().wait().await.unwrap();
        let store = RunStore::open(self.root.path(), &self.header.run, "project", "environment")
            .await
            .unwrap();
        self.closed = store.closed();
        self.faults = store.failure_injector();
        let (handle, task) = Self::spawn(store, self.fake.clone(), self.clock.clone());
        self.handle = handle;
        self.task = Some(task);
    }
    async fn close(mut self) {
        self.handle.shutdown().await.unwrap();
        self.task.take().unwrap().await.unwrap().unwrap();
        self.closed.wait().await.unwrap();
    }
}
#[tokio::test]
async fn pending_snapshot_is_committed_and_restores_the_original_question_without_another_store() {
    let mut t = Test::new(false, false).await;
    let first = t.question().await;
    let snapshot = t.gateway().pending();
    let view = RunStore::inspect(t.root.path(), &t.header.run)
        .await
        .unwrap();
    assert_eq!(snapshot.revision, view.state.revision);
    assert_eq!(
        first.question,
        view.state.questions.values().next().unwrap().id
    );
    assert_eq!(
        first.visit,
        view.state.questions.values().next().unwrap().visit
    );
    assert!(!format!("{first:?}").contains("Explicit operator decision"));
    t.restart(false).await;
    let restored = t.question().await;
    assert_eq!(restored.question, first.question);
    assert_eq!(restored.visit, first.visit);
    assert_eq!(restored.run, first.run);
    assert_eq!(restored.choices, first.choices);
    assert!(restored.revision > first.revision);
    assert!(!t.root.path().join("questions.sqlite3").exists());
    let receipt = t
        .gateway()
        .submit(Some(first.answer("approve").unwrap()))
        .await
        .unwrap()
        .unwrap();
    assert!(receipt.revision > first.revision);
    assert!(
        matches!(t.handle.status().view.state.phase, Phase::Paused),
        "a durable answer is not implicit resume"
    );
    t.handle.control(Control::Resume).await.unwrap();
    t.completed().await;
    t.close().await;
}
#[tokio::test]
async fn stale_duplicate_wrong_run_visit_revision_and_undeclared_answers_cannot_answer_a_new_question()
 {
    let mut t = Test::new(false, false).await;
    let first = t.question().await;
    for field in 0..5 {
        let mut answer = first.answer("approve").unwrap();
        match field {
            0 => answer.run = RunId::new("wrong-run").unwrap(),
            1 => answer.visit = VisitId::new("wrong-visit").unwrap(),
            2 => answer.revision = u64::MAX,
            3 => answer.revision = 0,
            _ => answer.choice = "not-declared".into(),
        };
        assert!(t.gateway().submit(Some(answer)).await.is_err());
    }
    assert!(t.handle.status().view.state.counters.is_empty());
    let answer = first.answer("revise").unwrap();
    t.gateway().submit(Some(answer.clone())).await.unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let question = t.question().await;
            if question.question != first.question {
                break question;
            }
            t.handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert_ne!(second.visit, first.visit);
    assert!(t.gateway().submit(Some(answer)).await.is_err());
    assert!(
        t.gateway()
            .submit(Some(first.answer("approve").unwrap()))
            .await
            .is_err()
    );
    assert_eq!(t.gateway().pending().questions[0].question, second.question);
    t.gateway()
        .submit(Some(second.answer("approve").unwrap()))
        .await
        .unwrap();
    t.completed().await;
    assert_eq!(
        t.handle
            .status()
            .view
            .state
            .counters
            .iter()
            .map(|count| count.count)
            .sum::<u64>(),
        2
    );
    t.close().await;
}
#[tokio::test]
async fn eof_disconnect_and_absent_input_never_approve_and_a_sibling_can_still_finish() {
    let mut t = Test::new(true, false).await;
    let question = t.question().await;
    let gateway = t.gateway();
    let revision = gateway.pending().revision;
    assert!(gateway.submit(None).await.unwrap().is_none());
    assert_eq!(gateway.pending().revision, revision);
    drop(gateway);
    let operation = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(request) = t.fake.starts().into_iter().next() {
                break request;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    t.fake
        .complete(&operation.key, Completion::Command { exit: Some(0) })
        .await
        .unwrap();
    assert_eq!(
        t.gateway().pending().questions[0].question,
        question.question
    );
    t.restart(false).await;
    let restored = t.question().await;
    assert_eq!(restored.question, question.question);
    assert_eq!(t.fake.starts().len(), 1);
    t.handle.control(Control::Resume).await.unwrap();
    t.gateway()
        .submit(Some(question.answer("approve").unwrap()))
        .await
        .unwrap();
    t.completed().await;
    assert_eq!(t.fake.starts().len(), 1);
    t.close().await;
}
#[tokio::test]
async fn answer_acknowledgement_requires_commit_and_lost_ack_recovers_sqlite_truth() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut t = Test::new(false, false).await;
        let question = t.question().await;
        t.faults.next_transition("human_choice", fault);
        assert!(
            t.gateway()
                .submit(Some(question.answer("approve").unwrap()))
                .await
                .is_err()
        );
        let stored = RunStore::inspect(t.root.path(), &t.header.run)
            .await
            .unwrap();
        if matches!(fault, CommitFault::AfterCommit) {
            assert!(stored.state.questions.is_empty());
            assert_eq!(stored.state.counters[0].count, 1);
        } else {
            assert_eq!(
                stored.state.questions.values().next().unwrap().id,
                question.question
            );
            assert!(stored.state.counters.is_empty());
        }
        t.restart(true).await;
        if matches!(fault, CommitFault::AfterCommit) {
            t.completed().await;
            assert!(
                t.gateway()
                    .submit(Some(question.answer("approve").unwrap()))
                    .await
                    .is_err()
            );
        } else {
            let restored = t.question().await;
            assert_eq!(restored.question, question.question);
            if matches!(t.handle.status().view.state.phase, Phase::Paused) {
                t.handle.control(Control::Resume).await.unwrap();
            }
            let receipt = t
                .gateway()
                .submit(Some(question.answer("approve").unwrap()))
                .await
                .unwrap()
                .unwrap();
            assert!(receipt.revision > question.revision);
            t.completed().await;
        }
        assert_eq!(t.handle.status().view.state.counters[0].count, 1);
        t.close().await;
    }
}
#[tokio::test]
async fn gateway_has_no_timer_and_human_only_waiting_is_excluded_but_parallel_work_counts_once() {
    let mut t = Test::new(true, false).await;
    let question = t.question().await;
    let request = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(request) = t.fake.starts().into_iter().next() {
                break request;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    t.clock.advance(Duration::from_secs(4)).unwrap();
    t.handle.control(Control::Tick).await.unwrap();
    assert_eq!(
        t.handle.status().view.state.runtime.consumed,
        Duration::from_secs(4)
    );
    t.fake
        .complete(&request.key, Completion::Command { exit: Some(0) })
        .await
        .unwrap();
    t.clock.advance(Duration::from_secs(100)).unwrap();
    assert!(t.gateway().submit(None).await.unwrap().is_none());
    t.handle.control(Control::Tick).await.unwrap();
    assert_eq!(
        t.handle.status().view.state.runtime.consumed,
        Duration::from_secs(4)
    );
    assert!(!t.handle.status().view.state.runtime.exhausted);
    t.gateway()
        .submit(Some(question.answer("approve").unwrap()))
        .await
        .unwrap();
    t.completed().await;
    assert_eq!(
        t.handle.status().view.state.runtime.consumed,
        Duration::from_secs(4)
    );
    t.close().await;
}
#[tokio::test]
async fn explicitly_counted_human_wait_keeps_the_runner_budget_policy() {
    let mut t = Test::new(false, true).await;
    t.clock.advance(Duration::from_secs(10)).unwrap();
    t.handle.control(Control::Tick).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = t.handle.status();
            if status.ready && matches!(status.view.state.phase, Phase::Paused) {
                assert!(status.view.state.runtime.exhausted);
                break;
            }
            t.handle.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(
        t.gateway().pending().questions.is_empty(),
        "budget abandonment must not synthesize a human answer"
    );
    t.close().await;
}
