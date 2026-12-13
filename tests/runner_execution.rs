use agentic_delivery_manager::{
    evaluation::evaluate,
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::{CloseObserver, CommitFault, FailureInjector, RunStore},
    runner::{Handle, Options, Runner, Status, fakes::*, ports::*, records::*},
    validation::validate_workflow,
};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
use tokio::task::JoinHandle;

fn frozen(code: &str) -> FrozenRun {
    let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
    let graph = evaluate(
        "runner_fixture.py",
        code,
        &BTreeMap::new(),
        &Limits::default(),
    )
    .unwrap();
    let graph = validate_workflow(
        graph,
        "runner_fixture.py",
        &factory.agents,
        &Limits::default(),
    )
    .unwrap();
    let workflow = graph.id.clone();
    factory.workflows.clear();
    factory.workflows.insert(
        workflow.clone(),
        SourcedWorkflow {
            source: "runner_fixture.py".into(),
            graph,
        },
    );
    factory
        .sources
        .insert("runner_fixture.py".into(), code.into());
    FrozenRun::new(
        factory,
        workflow,
        RunId::new("run").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
fn budget(mut header: FrozenRun, seconds: u64) -> FrozenRun {
    Arc::make_mut(&mut header.factory)
        .workflows
        .get_mut(&header.workflow)
        .unwrap()
        .graph
        .max_runtime_seconds = Some(seconds);
    header.fingerprint = header.factory.fingerprint().unwrap();
    header.validate().unwrap();
    header
}
struct Fixture {
    root: tempfile::TempDir,
    header: FrozenRun,
    fake: FakeExecutor,
    contexts: FakeContexts,
    clock: ManualClock,
    faults: FailureInjector,
    closed: CloseObserver,
    handle: Handle,
    task: Option<JoinHandle<Result<()>>>,
}
impl Fixture {
    async fn start(
        header: FrozenRun,
        options: Options,
        setup: impl FnOnce(&FakeExecutor, &FakeContexts),
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let fake = FakeExecutor::default();
        fake.register_run(header.run.clone());
        let contexts = FakeContexts::default();
        let clock = ManualClock::default();
        setup(&fake, &contexts);
        let store = RunStore::create(root.path(), header.clone()).await.unwrap();
        let faults = store.failure_injector();
        let closed = store.closed();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(fake.clone()),
            Arc::new(contexts.clone()),
            Arc::new(clock.clone()),
            options,
        )
        .unwrap();
        Self {
            root,
            header,
            fake,
            contexts,
            clock,
            faults,
            closed,
            handle,
            task: Some(task),
        }
    }
    async fn wait(&mut self, mut condition: impl FnMut(&Status) -> bool) -> Status {
        self.raw_wait(|s| (s.ready || s.problem.is_some()) && condition(s))
            .await
    }
    async fn raw_wait(&mut self, mut condition: impl FnMut(&Status) -> bool) -> Status {
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let status = self.handle.status();
                if condition(&status) {
                    return status;
                }
                assert!(
                    status.problem.is_none(),
                    "controller problem: {:?}",
                    status.problem
                );
                self.handle
                    .changed()
                    .await
                    .expect("controller exited while waiting");
            }
        })
        .await;
        result.unwrap_or_else(|_| {
            panic!(
                "wait timed out: phase {:?}, problem {:?}, reason {:?}",
                self.handle.status().view.state.phase,
                self.handle.status().problem,
                self.handle.status().view.state.pause_reason
            )
        })
    }
    async fn operation(&mut self, node: &str, index: usize) -> DispatchRequest {
        let fake = self.fake.clone();
        let node_owned = node.to_owned();
        self.wait(|s| {
            let starts: Vec<_> = fake
                .starts()
                .into_iter()
                .filter(|r| r.node == node_owned)
                .collect();
            starts.get(index).is_some_and(|r| {
                s.view
                    .state
                    .visits
                    .get(&r.visit)
                    .is_some_and(|v| v.status == VisitStatus::Running)
            })
        })
        .await;
        self.fake
            .starts()
            .into_iter()
            .filter(|r| r.node == node)
            .nth(index)
            .unwrap()
    }
    async fn restart(&mut self, options: Options) {
        assert!(self.task.is_none());
        let store = RunStore::open(self.root.path(), &self.header.run, "project", "environment")
            .await
            .unwrap();
        self.faults = store.failure_injector();
        self.closed = store.closed();
        let (handle, task) = Runner::spawn(
            store,
            Arc::new(self.fake.clone()),
            Arc::new(self.contexts.clone()),
            Arc::new(self.clock.clone()),
            options,
        )
        .unwrap();
        self.handle = handle;
        self.task = Some(task);
    }
    async fn crash(&mut self) {
        let task = self.task.take().unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(5), self.closed.clone().wait())
            .await
            .unwrap()
            .unwrap();
    }
    async fn stop(&mut self) -> Result<agentic_delivery_manager::run_store::RunView> {
        let result = tokio::time::timeout(Duration::from_secs(5), self.handle.shutdown())
            .await
            .expect("shutdown did not settle");
        let task = self
            .task
            .take()
            .unwrap()
            .await
            .expect("coordinator panicked");
        assert_eq!(result.is_ok(), task.is_ok());
        result
    }
}
async fn wait_for_port_calls(handle: &Handle, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !condition() {
            let _ = handle.control(Control::Tick).await;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("expected fake port call was not issued");
}
const LOOP: &str = r#"
from adm import workflow, agent, terminal, route
workflow('test','work',[agent('work','developer',['again','done']),terminal('done','Done','succeeded')],[route('work','again','work',max_traversals=3),route('work','done','done')])
"#;
const PARALLEL: &str = r#"
from adm import workflow, fork, join, agent, terminal, route
workflow('test','fork',[
 fork('fork',['left','right'],'joined'),agent('left','developer',['again','done']),agent('right','reviewer',['done']),
 join('joined','fork','done'),terminal('done','Done','succeeded')
],[route('left','again','left'),route('left','done','joined'),route('right','done','joined')])
"#;
fn session(request: &DispatchRequest) -> &SessionId {
    match &request.kind {
        RequestKind::Agent { session, .. } => session,
        _ => panic!("expected agent"),
    }
}
fn answer(header: &FrozenRun, question: &Question, choice: &str) -> HumanChoice {
    HumanChoice {
        run: header.run.clone(),
        question: question.id.clone(),
        visit: question.visit.clone(),
        choice: choice.into(),
    }
}

#[tokio::test]
async fn task_binding_is_explicit_and_sessions_are_isolated_by_task_agent_and_lineage() {
    let code = r#"
from adm import workflow, fork, join, agent, terminal, route
workflow('test','fork',[
 fork('fork',['left','right'],'joined'),
 agent('left','developer',['again','done'],context='task',session='reuse_task'),
 agent('right','developer',['done'],context='task',session='reuse_task'),
 join('joined','fork','done'),terminal('done','Done','succeeded')
],[route('left','again','left'),route('left','done','joined'),route('right','done','joined')])
"#;
    let left_path = vec![Branch {
        fork: "fork".into(),
        entry: "left".into(),
    }];
    let right_path = vec![Branch {
        fork: "fork".into(),
        entry: "right".into(),
    }];
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    f.wait(|s| {
        s.view
            .state
            .tokens
            .values()
            .filter(|t| t.position == TokenPosition::NeedsContext)
            .count()
            == 2
    })
    .await;
    assert!(f.fake.starts().is_empty());
    f.contexts.bind(
        "left",
        left_path.clone(),
        Some(TaskId::new("shared-task").unwrap()),
    );
    f.contexts.bind(
        "right",
        right_path,
        Some(TaskId::new("shared-task").unwrap()),
    );
    f.handle.control(Control::Tick).await.unwrap();
    let left0 = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    assert_ne!(session(&left0), session(&right));
    assert_eq!(left0.context.task, right.context.task);
    for req in [&left0, &right] {
        if let RequestKind::Agent {
            skills, outcomes, ..
        } = &req.kind
        {
            assert!(skills.is_empty());
            assert_eq!(
                outcomes,
                &if req.node == "left" {
                    vec!["again".to_owned(), "done".to_owned()]
                } else {
                    vec!["done".to_owned()]
                }
            );
        }
    }
    f.fake
        .complete(
            &left0.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let left1 = f.operation("left", 1).await;
    assert_eq!(session(&left0), session(&left1));
    assert_ne!(left0.visit, left1.visit);
    f.contexts
        .bind("left", left_path, Some(TaskId::new("new-task").unwrap()));
    f.fake
        .complete(
            &left1.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let left2 = f.operation("left", 2).await;
    assert_ne!(session(&left0), session(&left2));
    assert_eq!(left2.context.task.as_ref().unwrap().as_str(), "new-task");
    assert_eq!(
        f.handle.status().view.state.visits[&right.visit].context,
        right.context
    );
    f.fake
        .complete(
            &left2.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.fake
        .complete(
            &right.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn requests_expose_only_selected_skills_and_share_immutable_bundle_bytes() {
    let code = LOOP.replace("'developer'", "'reviewer'");
    let mut f = Fixture::start(frozen(&code), Options::default(), |_, _| {}).await;
    let first = f.operation("work", 0).await;
    f.fake
        .complete(
            &first.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let second = f.operation("work", 1).await;
    let (RequestKind::Agent { skills: a, .. }, RequestKind::Agent { skills: b, .. }) =
        (&first.kind, &second.kind)
    else {
        panic!()
    };
    assert_eq!(
        a.keys().map(String::as_str).collect::<Vec<_>>(),
        ["code-review"]
    );
    assert!(Arc::ptr_eq(&a["code-review"], &b["code-review"]));
    assert_eq!(
        a["code-review"].files,
        f.header.factory.skills["code-review"].files
    );
    f.fake
        .complete(
            &second.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn nested_rounds_join_once_and_old_receipts_cannot_release_a_new_round() {
    let code = r#"
from adm import workflow, fork, join, agent, terminal, route
workflow('test','outer',[
 fork('outer',['inner','other'],'outer_join'),fork('inner',['x','y'],'inner_join'),
 agent('x','developer',['again','done']),agent('y','reviewer',['done']),agent('other','developer',['done']),
 join('inner_join','inner','after_inner'),agent('after_inner','developer',['done']),
 join('outer_join','outer','assess'),agent('assess','reviewer',['again','done']),terminal('done','Done','succeeded')
],[route('x','again','x'),route('x','done','inner_join'),route('y','done','inner_join'),route('other','done','outer_join'),route('after_inner','done','outer_join'),route('assess','again','outer'),route('assess','done','done')])
"#;
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    let x = f.operation("x", 0).await;
    let y = f.operation("y", 0).await;
    let other = f.operation("other", 0).await;
    let old_rounds: BTreeMap<_, _> = f
        .handle
        .status()
        .view
        .state
        .rounds
        .values()
        .map(|r| (r.fork.clone(), r.id.clone()))
        .collect();
    assert_eq!(old_rounds.len(), 2);
    f.fake
        .complete(
            &x.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let x = f.operation("x", 1).await;
    f.fake
        .complete(
            &other.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.fake
        .complete(
            &x.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.fake
        .complete(
            &y.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let after = f.operation("after_inner", 0).await;
    assert_eq!(f.handle.status().view.state.rounds.len(), 1);
    f.fake
        .complete(
            &after.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let assess = f.operation("assess", 0).await;
    assert!(f.handle.status().view.state.rounds.is_empty());
    f.fake
        .complete(
            &assess.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let x2 = f.operation("x", 2).await;
    let y2 = f.operation("y", 1).await;
    let other2 = f.operation("other", 1).await;
    for round in f.handle.status().view.state.rounds.values() {
        assert_ne!(old_rounds[&round.fork], round.id);
        assert!(round.arrived.is_empty());
    }
    let old = Observation {
        key: x.key.clone(),
        visit: x.visit.clone(),
        epoch: x.epoch,
        completion: Completion::Agent {
            outcome: "done".into(),
        },
    };
    assert!(f.handle.observe(old).await.unwrap().duplicate);
    assert!(
        f.handle
            .status()
            .view
            .state
            .rounds
            .values()
            .all(|r| r.arrived.is_empty())
    );
    let foreign = Observation {
        key: other.key,
        visit: x2.visit.clone(),
        epoch: x2.epoch,
        completion: Completion::Agent {
            outcome: "done".into(),
        },
    };
    assert!(f.handle.observe(foreign).await.is_err());
    for req in [x2, y2, other2] {
        f.fake
            .complete(
                &req.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
    }
    let after = f.operation("after_inner", 1).await;
    f.fake
        .complete(
            &after.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let assess = f.operation("assess", 1).await;
    f.fake
        .complete(
            &assess.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn human_waiting_preserves_siblings_and_choices_during_pause_wait_for_resume() {
    let code = r#"
from adm import workflow, fork, join, human, agent, terminal, route
workflow('test','fork',[fork('fork',['ask','work'],'joined'),human('ask','Next?',{'go':'Continue','stop':'Stop'}),agent('work','developer',['done']),join('joined','fork','done'),terminal('done','Done','succeeded')],[route('ask','go','joined'),route('ask','stop','joined'),route('work','done','joined')])
"#;
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    f.fake
        .complete(
            &work.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let waiting = f
        .wait(|s| {
            s.view.state.rounds.values().any(|r| r.arrived.len() == 1)
                && matches!(s.view.state.phase, Phase::Waiting)
        })
        .await;
    let q = waiting
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(q.answer, None);
    assert_eq!(f.fake.starts().len(), 1);
    let mut wrong = answer(&f.header, &q, "go");
    wrong.question = QuestionId::new("question-999999").unwrap();
    assert!(f.handle.control(Control::Choice(wrong)).await.is_err());
    assert!(
        f.handle
            .control(Control::Choice(answer(&f.header, &q, "invented")))
            .await
            .is_err()
    );
    assert_eq!(f.handle.status().view.state.questions[&q.id].answer, None);
    f.handle.control(Control::Pause).await.unwrap();
    f.handle
        .control(Control::Choice(answer(&f.header, &q, "go")))
        .await
        .unwrap();
    let held = f.handle.status();
    assert!(matches!(held.view.state.phase, Phase::Paused));
    assert_eq!(
        held.view.state.questions[&q.id].answer.as_deref(),
        Some("go")
    );
    assert_eq!(
        held.view
            .state
            .rounds
            .values()
            .next()
            .unwrap()
            .arrived
            .len(),
        1
    );
    f.handle.control(Control::Resume).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert!(
        f.handle
            .control(Control::Choice(answer(&f.header, &q, "go")))
            .await
            .is_err()
    );
    f.stop().await.unwrap();
}

#[tokio::test]
async fn fourth_rework_after_restart_is_denied_without_repeating_the_suspended_visit() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
    for index in 0..3 {
        let work = f.operation("work", index).await;
        f.fake
            .complete(
                &work.key,
                Completion::Agent {
                    outcome: "again".into(),
                },
            )
            .await
            .unwrap();
    }
    let fourth = f.operation("work", 3).await;
    assert_eq!(f.handle.status().view.state.counters[0].count, 3);
    f.stop().await.unwrap();
    f.restart(Options::default()).await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    f.handle.control(Control::Resume).await.unwrap();
    let resumed = f.operation("work", 3).await;
    assert_eq!(resumed.visit, fourth.visit);
    assert_eq!(f.fake.starts().len(), 4);
    assert_eq!(f.fake.reattachments().last().unwrap().visit, fourth.visit);
    f.fake
        .complete(
            &fourth.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let paused = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(paused.view.state.counters[0].count, 3);
    assert!(f.handle.control(Control::Resume).await.is_err());
    assert_eq!(f.fake.starts().len(), 4);
    f.stop().await.unwrap();
}

#[tokio::test]
async fn task_allowances_are_separate_while_explicit_proposal_allowances_are_shared() {
    for proposal_scope in [false, true] {
        let scope = if proposal_scope {
            ",limit_scope='proposal'"
        } else {
            ""
        };
        let code = format!(
            "from adm import workflow, agent, terminal, route\nworkflow('test','pick',[agent('pick','coordinator',['ready','done']),agent('work','developer',['rework','next'],context='task'),terminal('done','Done','succeeded')],[route('pick','ready','work'),route('pick','done','done'),route('work','rework','work',max_traversals=1{scope}),route('work','next','pick')])"
        );
        let mut f = Fixture::start(frozen(&code), Options::default(), |_, contexts| {
            contexts.bind("work", vec![], Some(TaskId::new("a").unwrap()))
        })
        .await;
        let pick = f.operation("pick", 0).await;
        f.fake
            .complete(
                &pick.key,
                Completion::Agent {
                    outcome: "ready".into(),
                },
            )
            .await
            .unwrap();
        let a = f.operation("work", 0).await;
        f.fake
            .complete(
                &a.key,
                Completion::Agent {
                    outcome: "rework".into(),
                },
            )
            .await
            .unwrap();
        let a = f.operation("work", 1).await;
        f.fake
            .complete(
                &a.key,
                Completion::Agent {
                    outcome: "next".into(),
                },
            )
            .await
            .unwrap();
        let pick = f.operation("pick", 1).await;
        f.contexts
            .bind("work", vec![], Some(TaskId::new("b").unwrap()));
        f.fake
            .complete(
                &pick.key,
                Completion::Agent {
                    outcome: "ready".into(),
                },
            )
            .await
            .unwrap();
        let b = f.operation("work", 2).await;
        assert_eq!(b.context.task.as_ref().unwrap().as_str(), "b");
        f.fake
            .complete(
                &b.key,
                Completion::Agent {
                    outcome: "rework".into(),
                },
            )
            .await
            .unwrap();
        if proposal_scope {
            let paused = f
                .wait(|s| matches!(s.view.state.phase, Phase::Paused))
                .await;
            assert_eq!(paused.view.state.counters.len(), 1);
            assert_eq!(paused.view.state.counters[0].count, 1);
        } else {
            let b = f.operation("work", 3).await;
            assert_eq!(f.handle.status().view.state.counters.len(), 2);
            f.fake
                .complete(
                    &b.key,
                    Completion::Agent {
                        outcome: "next".into(),
                    },
                )
                .await
                .unwrap();
            let pick = f.operation("pick", 2).await;
            f.fake
                .complete(
                    &pick.key,
                    Completion::Agent {
                        outcome: "done".into(),
                    },
                )
                .await
                .unwrap();
            f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
                .await;
        }
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn declared_pathway_handler_does_not_increment_or_reset_exhausted_allowance() {
    let code = r#"
from adm import workflow, agent, human, terminal, route
workflow('test','work',[agent('work','developer',['again','done']),human('ask','Next?',{'retry':'Retry','stop':'Stop'}),terminal('done','Done','blocked')],[route('work','again','work',max_traversals=1,on_limit='ask'),route('work','done','done'),route('ask','retry','work'),route('ask','stop','done')])
"#;
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    for index in 0..2 {
        let work = f.operation("work", index).await;
        f.fake
            .complete(
                &work.key,
                Completion::Agent {
                    outcome: "again".into(),
                },
            )
            .await
            .unwrap();
    }
    let waiting = f
        .wait(|s| {
            matches!(s.view.state.phase, Phase::Waiting) && !s.view.state.questions.is_empty()
        })
        .await;
    let first = waiting
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(waiting.view.state.counters[0].count, 1);
    f.handle
        .control(Control::Choice(answer(&f.header, &first, "retry")))
        .await
        .unwrap();
    let work = f.operation("work", 2).await;
    f.fake
        .complete(
            &work.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let waiting = f
        .wait(|s| {
            matches!(s.view.state.phase, Phase::Waiting) && !s.view.state.questions.is_empty()
        })
        .await;
    let second = waiting
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    assert_ne!(first.id, second.id);
    assert_eq!(waiting.view.state.counters[0].count, 1);
    assert!(
        f.handle
            .control(Control::Choice(answer(&f.header, &first, "retry")))
            .await
            .is_err()
    );
    assert_eq!(
        f.handle.status().view.state.questions[&second.id].answer,
        None
    );
    f.handle
        .control(Control::Choice(answer(&f.header, &second, "stop")))
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn task_session_reuse_never_crosses_agent_identity() {
    let code = r#"
from adm import workflow, agent, terminal, route
workflow('test','implement',[agent('implement','developer',['ready'],context='task',session='reuse_task'),agent('review','reviewer',['changes','approved'],context='task',session='reuse_task'),terminal('done','Done','succeeded')],[route('implement','ready','review'),route('review','changes','implement'),route('review','approved','done')])
"#;
    let mut f = Fixture::start(frozen(code), Options::default(), |_, contexts| {
        contexts.bind("implement", vec![], Some(TaskId::new("task").unwrap()))
    })
    .await;
    let dev0 = f.operation("implement", 0).await;
    f.fake
        .complete(
            &dev0.key,
            Completion::Agent {
                outcome: "ready".into(),
            },
        )
        .await
        .unwrap();
    let review0 = f.operation("review", 0).await;
    assert_ne!(session(&dev0), session(&review0));
    f.fake
        .complete(
            &review0.key,
            Completion::Agent {
                outcome: "changes".into(),
            },
        )
        .await
        .unwrap();
    let dev1 = f.operation("implement", 1).await;
    assert_eq!(session(&dev0), session(&dev1));
    f.fake
        .complete(
            &dev1.key,
            Completion::Agent {
                outcome: "ready".into(),
            },
        )
        .await
        .unwrap();
    let review1 = f.operation("review", 1).await;
    assert_eq!(session(&review0), session(&review1));
    f.fake
        .complete(
            &review1.key,
            Completion::Agent {
                outcome: "approved".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn concurrent_duplicate_receipts_apply_one_allowance_and_transition() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    let completion = Completion::Agent {
        outcome: "again".into(),
    };
    f.fake
        .set_evidence(&work.key, Evidence::Completed(completion.clone()))
        .unwrap();
    let event = Observation {
        key: work.key,
        visit: work.visit,
        epoch: work.epoch,
        completion,
    };
    let a = f.handle.clone();
    let b = f.handle.clone();
    let (a, b) = tokio::join!(a.observe(event.clone()), b.observe(event));
    assert_ne!(a.unwrap().duplicate, b.unwrap().duplicate);
    let next = f.operation("work", 1).await;
    assert_eq!(f.handle.status().view.state.counters[0].count, 1);
    assert_eq!(f.fake.starts().len(), 2);
    f.fake
        .complete(
            &next.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn frozen_agent_execution_does_not_reevaluate_captured_python() {
    let mut header = frozen(LOOP);
    let factory = Arc::make_mut(&mut header.factory);
    factory.sources.clear();
    factory.declaration_api = "invalid Python is never executed".into();
    header.fingerprint = header.factory.fingerprint().unwrap();
    let mut f = Fixture::start(header, Options::default(), |fake, _| {
        fake.script(
            "work",
            [Evidence::Completed(Completion::Agent {
                outcome: "done".into(),
            })],
        )
    })
    .await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(f.fake.starts().len(), 1);
    f.stop().await.unwrap();
}

#[tokio::test]
async fn fake_agents_commands_and_selected_skill_scripts_have_no_delivery_side_effects() {
    let outside = tempfile::tempdir().unwrap();
    let sentinel = outside.path().join("SHOULD_NOT_EXIST");
    let command = serde_json::to_string(&format!("touch {}", sentinel.display())).unwrap();
    let code = format!(
        "from adm import workflow, command, agent, terminal, route\nworkflow('test','cmd',[command('cmd',['sh','-c',{command}]),agent('review','reviewer',['done']),terminal('done','Done','succeeded')],[route('cmd','exited_zero','review'),route('cmd','exited_nonzero','review'),route('cmd','launch_error','review'),route('review','done','done')])"
    );
    let mut header = frozen(&code);
    Arc::make_mut(&mut header.factory)
        .skills
        .get_mut("code-review")
        .unwrap()
        .files
        .insert(
            "scripts/sentinel.sh".into(),
            format!("touch {}", sentinel.display()).into_bytes(),
        );
    header.fingerprint = header.factory.fingerprint().unwrap();
    let mut f = Fixture::start(header, Options::default(), |fake, _| {
        fake.script(
            "cmd",
            [Evidence::Completed(Completion::Command { exit: Some(0) })],
        );
        fake.script(
            "review",
            [Evidence::Completed(Completion::Agent {
                outcome: "done".into(),
            })],
        );
    })
    .await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(f.fake.starts().len(), 2);
    assert!(!sentinel.exists());
    f.stop().await.unwrap();
}

#[tokio::test]
async fn human_only_time_is_excluded_by_default_and_pause_time_is_always_excluded() {
    for include in [false, true] {
        let code = format!(
            "from adm import workflow, human, terminal, route\nworkflow('test','ask',[human('ask','Continue?',{{'go':'Go'}}),terminal('done','Done','succeeded')],[route('ask','go','done')],max_runtime_seconds=100,count_human_wait={})",
            if include { "True" } else { "False" }
        );
        let mut f = Fixture::start(frozen(&code), Options::default(), |_, _| {}).await;
        let waiting = f
            .wait(|s| matches!(s.view.state.phase, Phase::Waiting))
            .await;
        let q = waiting
            .view
            .state
            .questions
            .values()
            .next()
            .unwrap()
            .clone();
        f.clock.advance(Duration::from_secs(10)).unwrap();
        let timed = f.handle.control(Control::Tick).await.unwrap();
        assert_eq!(
            timed.state.runtime.consumed,
            Duration::from_secs(if include { 10 } else { 0 })
        );
        f.handle.control(Control::Pause).await.unwrap();
        f.clock.advance(Duration::from_secs(1000)).unwrap();
        let paused = f.handle.control(Control::Tick).await.unwrap();
        assert_eq!(paused.state.runtime.consumed, timed.state.runtime.consumed);
        f.handle.control(Control::Resume).await.unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Waiting))
            .await;
        f.clock.advance(Duration::from_secs(1)).unwrap();
        assert_eq!(
            f.handle
                .control(Control::Tick)
                .await
                .unwrap()
                .state
                .runtime
                .consumed,
            Duration::from_secs(if include { 11 } else { 0 })
        );
        f.handle
            .control(Control::Choice(answer(&f.header, &q, "go")))
            .await
            .unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn mixed_parallel_work_counts_once_then_human_only_waiting_stops_the_clock() {
    let code = r#"
from adm import workflow, fork, join, human, agent, terminal, route
workflow('test','fork',[fork('fork',['ask','a','b'],'joined'),human('ask','Continue?',{'go':'Go'}),agent('a','developer',['done']),agent('b','reviewer',['done']),join('joined','fork','done'),terminal('done','Done','succeeded')],[route('ask','go','joined'),route('a','done','joined'),route('b','done','joined')],max_runtime_seconds=100)
"#;
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    let a = f.operation("a", 0).await;
    let b = f.operation("b", 0).await;
    f.clock.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(10)
    );
    f.fake
        .complete(
            &a.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.fake
        .complete(
            &b.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let waiting = f
        .wait(|s| {
            matches!(s.view.state.phase, Phase::Waiting)
                && s.view.state.rounds.values().any(|r| r.arrived.len() == 2)
        })
        .await;
    let q = waiting
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    f.clock.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(10)
    );
    f.handle
        .control(Control::Choice(answer(&f.header, &q, "go")))
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn administrative_pause_waits_for_quiescence_and_charges_cancellation_delay() {
    let options = Options {
        cancellation_grace: Duration::from_secs(5),
        ..Options::default()
    };
    let mut f = Fixture::start(frozen(LOOP), options, |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let work = f.operation("work", 0).await;
    let pause = tokio::spawn({
        let handle = f.handle.clone();
        async move { handle.control(Control::Pause).await }
    });
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping))
        .await;
    assert!(!pause.is_finished());
    f.clock.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(2)
    );
    f.fake.set_evidence(&work.key, Evidence::Suspended).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    pause.await.unwrap().unwrap();
    f.clock.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(2)
    );
    f.handle.control(Control::Resume).await.unwrap();
    f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(3)
    );
    assert_eq!(f.fake.starts().len(), 1);
    f.fake
        .complete(
            &work.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn cancellation_grace_never_fabricates_a_successful_pause() {
    let options = Options {
        cancellation_grace: Duration::from_secs(3),
        ..Options::default()
    };
    let mut f = Fixture::start(frozen(LOOP), options, |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let work = f.operation("work", 0).await;
    let pause = tokio::spawn({
        let handle = f.handle.clone();
        async move { handle.control(Control::Pause).await }
    });
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping))
        .await;
    f.clock.advance(Duration::from_secs(3)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let required = f
        .wait(|s| matches!(s.view.state.phase, Phase::ReconciliationRequired))
        .await;
    assert_eq!(required.view.state.runtime.consumed, Duration::from_secs(3));
    assert!(pause.await.unwrap().is_err());
    for _ in 0..3 {
        assert!(matches!(
            f.handle.control(Control::Tick).await.unwrap().state.phase,
            Phase::ReconciliationRequired
        ));
    }
    assert_eq!(
        f.fake.inspect(work.control()).await.unwrap(),
        Evidence::Running
    );
    f.fake.set_evidence(&work.key, Evidence::Suspended).unwrap();
    f.handle.control(Control::Reconcile).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn checkpointed_nine_of_ten_seconds_resumes_with_one_second_not_a_new_budget() {
    let mut f = Fixture::start(budget(frozen(LOOP), 10), Options::default(), |_, _| {}).await;
    f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(9)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(9)
    );
    f.stop().await.unwrap();
    f.clock.advance(Duration::from_secs(10000)).unwrap();
    f.fake.inspection_gate().close();
    f.restart(Options::default()).await;
    f.raw_wait(|s| matches!(s.view.state.phase, Phase::Reconciling))
        .await;
    f.clock.advance(Duration::from_secs(500)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(9),
        "rechecking an effective pause must not consume its remaining budget"
    );
    f.fake.inspection_gate().open();
    let paused = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(paused.view.state.runtime.consumed, Duration::from_secs(9));
    f.handle.control(Control::Resume).await.unwrap();
    f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(1)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let expired = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused) && s.view.state.runtime.exhausted)
        .await;
    assert_eq!(expired.view.state.runtime.consumed, Duration::from_secs(10));
    assert!(f.handle.control(Control::Resume).await.is_err());
    assert_eq!(f.fake.starts().len(), 1);
    f.stop().await.unwrap();
}

#[tokio::test]
async fn unclean_stop_discloses_unmeasured_time_instead_of_guessing_from_downtime() {
    let mut f = Fixture::start(budget(frozen(LOOP), 100), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(9)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    f.clock.advance(Duration::from_secs(2)).unwrap();
    f.crash().await;
    let stored = RunStore::inspect(f.root.path(), &f.header.run)
        .await
        .unwrap();
    assert_eq!(stored.state.runtime.consumed, Duration::from_secs(9));
    assert!(stored.checkpoint_uncertainty());
    f.clock.advance(Duration::from_secs(1000)).unwrap();
    f.restart(Options::default()).await;
    let resumed = f.operation("work", 0).await;
    assert_eq!(resumed.visit, work.visit);
    assert!(f.handle.status().view.state.runtime.unmeasured_tail);
    assert_eq!(
        f.handle.status().view.state.runtime.consumed,
        Duration::from_secs(9)
    );
    assert_eq!(f.fake.starts().len(), 1);
    f.fake
        .complete(
            &work.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn periodic_checkpoint_observes_expiry_without_a_completion_or_control_tick() {
    let options = Options {
        checkpoint_interval: Duration::from_millis(1),
        ..Options::default()
    };
    let mut f = Fixture::start(budget(frozen(LOOP), 1), options, |_, _| {}).await;
    f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(1)).unwrap();
    let expired = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused) && s.view.state.runtime.exhausted)
        .await;
    assert_eq!(expired.view.state.runtime.consumed, Duration::from_secs(1));
    f.stop().await.unwrap();
}

#[tokio::test]
async fn unrepresentable_resource_settings_fail_before_dispatch_instead_of_panicking() {
    for options in [
        Options {
            max_in_flight: 0,
            ..Options::default()
        },
        Options {
            event_capacity: usize::MAX,
            ..Options::default()
        },
        Options {
            checkpoint_interval: Duration::MAX,
            ..Options::default()
        },
    ] {
        let root = tempfile::tempdir().unwrap();
        let header = frozen(LOOP);
        let store = RunStore::create(root.path(), header).await.unwrap();
        let closed = store.closed();
        let fake = FakeExecutor::default();
        assert!(
            Runner::spawn(
                store,
                Arc::new(fake.clone()),
                Arc::new(FakeContexts::default()),
                Arc::new(ManualClock::default()),
                options
            )
            .is_err()
        );
        closed.wait().await.unwrap();
        assert!(fake.starts().is_empty());
    }
}

const RUNTIME_HANDLER: &str = r#"
from adm import workflow, fork, join, agent, human, terminal, route
workflow('test','fork',[fork('fork',['left','right'],'joined'),agent('left','developer',['done']),agent('right','reviewer',['done']),join('joined','fork','normal_done'),terminal('normal_done','Normal','succeeded'),human('limit','Runtime expired',{'stop':'Stop'}),terminal('limit_done','Limit handled','blocked')],[route('left','done','joined'),route('right','done','joined'),route('limit','stop','limit_done')],max_runtime_seconds=5,count_human_wait=True,on_runtime_limit='limit')
"#;

#[tokio::test]
async fn runtime_handler_waits_for_quiescence_ignores_old_rounds_and_survives_restart_once() {
    let mut header = frozen(RUNTIME_HANDLER);
    for node in &mut Arc::make_mut(&mut header.factory)
        .workflows
        .get_mut(&header.workflow)
        .unwrap()
        .graph
        .nodes
    {
        if let agentic_delivery_manager::model::Node::Agent { context, .. } = node {
            *context = agentic_delivery_manager::model::Context::Task;
        }
    }
    header.fingerprint = header.factory.fingerprint().unwrap();
    let mut f = Fixture::start(header, Options::default(), |fake, contexts| {
        fake.delay_cancellation(true);
        for branch in ["left", "right"] {
            contexts.bind(
                branch,
                vec![Branch {
                    fork: "fork".into(),
                    entry: branch.into(),
                }],
                Some(TaskId::new(branch).unwrap()),
            );
        }
    })
    .await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.clock.advance(Duration::from_secs(5)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let stopping = f
        .wait(|s| s.view.state.runtime.exhausted && matches!(s.view.state.phase, Phase::Stopping))
        .await;
    assert!(!stopping.view.state.runtime.handler_started);
    assert!(stopping.view.state.questions.is_empty());
    assert!(stopping.view.state.rounds.values().all(|r| r.abandoned));
    f.fake.set_evidence(&left.key, Evidence::Suspended).unwrap();
    f.fake
        .set_evidence(&right.key, Evidence::Suspended)
        .unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let handler = f
        .wait(|s| s.view.state.runtime.handler_started && !s.view.state.questions.is_empty())
        .await;
    let question = handler
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    assert!(left.context.task.is_some() && right.context.task.is_some());
    assert!(
        handler.view.state.visits[&question.visit]
            .context
            .task
            .is_none(),
        "global handler must retain the suspended parent's context, not a sibling task"
    );
    assert!(handler.view.state.rounds.is_empty());
    let late = Observation {
        key: left.key.clone(),
        visit: left.visit,
        epoch: left.epoch,
        completion: Completion::Agent {
            outcome: "done".into(),
        },
    };
    assert!(f.handle.observe(late).await.is_err());
    f.clock.advance(Duration::from_secs(1000)).unwrap();
    let over = f.handle.control(Control::Tick).await.unwrap();
    assert_eq!(over.state.runtime.consumed, Duration::from_secs(1005));
    assert!(over.state.runtime.exhausted);
    assert_eq!(
        over.state.questions.values().next().unwrap().id,
        question.id
    );
    f.stop().await.unwrap();
    f.clock.advance(Duration::from_secs(500)).unwrap();
    f.restart(Options::default()).await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(
        f.handle.status().view.state.runtime.consumed,
        Duration::from_secs(1005)
    );
    f.handle.control(Control::Resume).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Waiting))
        .await;
    assert_eq!(
        f.handle
            .status()
            .view
            .state
            .questions
            .values()
            .next()
            .unwrap()
            .id,
        question.id
    );
    assert_eq!(f.fake.starts().len(), 2);
    f.handle
        .control(Control::Choice(answer(&f.header, &question, "stop")))
        .await
        .unwrap();
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(
        done.view.state.phase,
        Phase::Completed {
            result: agentic_delivery_manager::model::TerminalResult::Blocked
        }
    );
    f.stop().await.unwrap();
}

#[tokio::test]
async fn runtime_expiry_during_administrative_stop_stays_held_across_restart_until_resume() {
    let mut f = Fixture::start(frozen(RUNTIME_HANDLER), Options::default(), |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.clock.advance(Duration::from_secs(4)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let pause = tokio::spawn({
        let handle = f.handle.clone();
        async move { handle.control(Control::Pause).await }
    });
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping) && s.view.state.administrative_hold)
        .await;
    f.clock.advance(Duration::from_secs(1)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    assert!(f.handle.status().view.state.runtime.exhausted);
    f.fake.set_evidence(&left.key, Evidence::Suspended).unwrap();
    f.fake
        .set_evidence(&right.key, Evidence::Suspended)
        .unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let held = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    pause.await.unwrap().unwrap();
    assert!(!held.view.state.runtime.handler_started);
    assert!(held.view.state.tokens.is_empty());
    f.stop().await.unwrap();
    f.clock.advance(Duration::from_secs(1000)).unwrap();
    f.restart(Options::default()).await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert!(!f.handle.status().view.state.runtime.handler_started);
    f.handle.control(Control::Resume).await.unwrap();
    let handler = f
        .wait(|s| s.view.state.runtime.handler_started && !s.view.state.questions.is_empty())
        .await;
    let question = handler
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(f.fake.starts().len(), 2);
    assert_eq!(handler.view.state.runtime.consumed, Duration::from_secs(5));
    f.handle
        .control(Control::Choice(answer(&f.header, &question, "stop")))
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn partial_fork_restart_preserves_round_receipts_task_binding_and_parent_context() {
    use agentic_delivery_manager::model::{Context, Node, Route, SessionPolicy};
    let mut header = frozen(PARALLEL);
    let graph = &mut Arc::make_mut(&mut header.factory)
        .workflows
        .get_mut(&header.workflow)
        .unwrap()
        .graph;
    for node in &mut graph.nodes {
        if let Node::Agent {
            context, session, ..
        } = node
        {
            *context = Context::Task;
            *session = SessionPolicy::ReuseTask;
        }
        if let Node::Join { next, .. } = node {
            *next = "after".into();
        }
    }
    graph.nodes.push(Node::Agent {
        id: "after".into(),
        agent: "developer".into(),
        outcomes: vec!["done".into()],
        context: Context::Task,
        session: SessionPolicy::Fresh,
    });
    graph.routes.push(Route {
        source: "after".into(),
        outcome: "done".into(),
        target: "done".into(),
        max_traversals: None,
        limit_scope: None,
        on_limit: None,
    });
    header.fingerprint = header.factory.fingerprint().unwrap();
    let left_path = vec![Branch {
        fork: "fork".into(),
        entry: "left".into(),
    }];
    let right_path = vec![Branch {
        fork: "fork".into(),
        entry: "right".into(),
    }];
    let mut f = Fixture::start(header, Options::default(), |_, contexts| {
        contexts.bind("left", left_path, Some(TaskId::new("a").unwrap()));
        contexts.bind("right", right_path.clone(), Some(TaskId::new("b").unwrap()));
    })
    .await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let partial = f
        .wait(|s| s.view.state.rounds.values().any(|r| r.arrived.len() == 1))
        .await;
    let round = partial
        .view
        .state
        .rounds
        .values()
        .next()
        .unwrap()
        .id
        .clone();
    f.stop().await.unwrap();
    f.contexts.bind(
        "right",
        right_path,
        Some(TaskId::new("different-task").unwrap()),
    );
    f.restart(Options::default()).await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    f.handle.control(Control::Resume).await.unwrap();
    f.operation("right", 0).await;
    let resume = f.fake.reattachments().last().unwrap().clone();
    assert_eq!(resume.visit, right.visit);
    assert_eq!(resume.context, right.context);
    assert_eq!(session(&resume), session(&right));
    assert_eq!(f.fake.starts().len(), 2);
    assert_eq!(f.handle.status().view.state.rounds[&round].arrived.len(), 1);
    f.fake
        .complete(
            &right.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| {
        s.view
            .state
            .tokens
            .values()
            .any(|t| t.node == "after" && t.position == TokenPosition::NeedsContext)
    })
    .await;
    assert_eq!(
        f.fake.starts().len(),
        2,
        "join must restore the unbound parent, not a child's task"
    );
    f.contexts
        .bind("after", vec![], Some(TaskId::new("parent-task").unwrap()));
    f.handle.control(Control::Tick).await.unwrap();
    let after = f.operation("after", 0).await;
    assert_eq!(after.context.task.as_ref().unwrap().as_str(), "parent-task");
    f.fake
        .complete(
            &after.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn first_committed_terminal_or_expiry_wins_without_reopening_completed_work() {
    let mut f = Fixture::start(budget(frozen(LOOP), 5), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(4)).unwrap();
    f.fake
        .complete(
            &work.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.clock.advance(Duration::from_secs(10)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    assert_eq!(f.handle.status().view.state, done.view.state);
    f.stop().await.unwrap();
    let mut f = Fixture::start(budget(frozen(LOOP), 5), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    f.clock.advance(Duration::from_secs(5)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused) && s.view.state.runtime.exhausted)
        .await;
    assert!(
        f.handle
            .observe(Observation {
                key: work.key,
                visit: work.visit,
                epoch: work.epoch,
                completion: Completion::Agent {
                    outcome: "done".into()
                }
            })
            .await
            .is_err()
    );
    assert!(matches!(f.handle.status().view.state.phase, Phase::Paused));
    f.stop().await.unwrap();
}

#[tokio::test]
async fn shutdown_acknowledges_only_durable_quiescence_and_released_local_ownership() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let work = f.operation("work", 0).await;
    let shutdown = tokio::spawn({
        let handle = f.handle.clone();
        async move { handle.shutdown().await }
    });
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping))
        .await;
    assert!(!shutdown.is_finished());
    f.clock.advance(Duration::from_secs(2)).unwrap();
    assert!(
        f.handle.control(Control::Tick).await.is_err(),
        "shutdown closes the control endpoint rather than indefinitely queueing requests"
    );
    f.fake.set_evidence(&work.key, Evidence::Suspended).unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(5), shutdown)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    f.task.take().unwrap().await.unwrap().unwrap();
    assert!(matches!(stopped.state.phase, Phase::Paused));
    assert!(stopped.state.clean_checkpoint);
    assert_eq!(stopped.state.runtime.consumed, Duration::from_secs(2));
    assert_eq!(
        f.fake.inspect(work.control()).await.unwrap(),
        Evidence::Suspended
    );
    let reopened = RunStore::open(f.root.path(), &f.header.run, "project", "environment")
        .await
        .unwrap();
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn finished_command_without_a_persisted_receipt_is_reconciled_not_retried() {
    let code = "from adm import workflow, command, terminal, route\nworkflow('test','cmd',[command('cmd',['NEVER_EXECUTED']),terminal('done','Done','succeeded')],[route('cmd','exited_zero','done'),route('cmd','exited_nonzero','done'),route('cmd','launch_error','done')])";
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    let command = f.operation("cmd", 0).await;
    f.crash().await;
    assert!(
        f.fake
            .complete(&command.key, Completion::Command { exit: Some(0) })
            .await
            .is_err()
    );
    f.restart(Options::default()).await;
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(f.fake.starts().len(), 1);
    assert!(f.fake.reattachments().is_empty());
    assert!(done.view.state.epoch > command.epoch);
    assert!(
        f.handle
            .observe(Observation {
                key: command.key.clone(),
                visit: command.visit,
                epoch: command.epoch,
                completion: Completion::Command { exit: Some(0) }
            })
            .await
            .unwrap()
            .duplicate
    );
    assert_eq!(f.handle.status().view.state, done.view.state);
    f.stop().await.unwrap();
}

#[tokio::test]
async fn running_operation_reattaches_original_visit_and_session_under_a_new_epoch() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
    let original = f.operation("work", 0).await;
    f.crash().await;
    f.restart(Options::default()).await;
    f.operation("work", 0).await;
    let attached = f.fake.reattachments().last().unwrap().clone();
    assert_eq!(attached.key, original.key);
    assert_eq!(attached.visit, original.visit);
    assert_eq!(attached.kind, original.kind);
    assert_eq!(attached.context, original.context);
    assert!(attached.epoch > original.epoch);
    assert_eq!(f.fake.starts().len(), 1);
    let old = Observation {
        key: original.key.clone(),
        visit: original.visit,
        epoch: original.epoch,
        completion: Completion::Agent {
            outcome: "done".into(),
        },
    };
    assert!(f.handle.observe(old).await.is_err());
    f.fake
        .complete(
            &original.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn authoritative_never_started_evidence_dispatches_the_original_intent_identity() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |fake, _| {
        fake.start_gate().close()
    })
    .await;
    let prepared = f
        .wait(|s| {
            s.view
                .state
                .visits
                .values()
                .any(|v| v.operation.is_some() && v.status == VisitStatus::Intent)
        })
        .await;
    let visit = prepared.view.state.visits.values().next().unwrap().clone();
    assert!(f.fake.starts().is_empty());
    f.crash().await;
    f.fake.start_gate().open();
    f.restart(Options::default()).await;
    let started = f.operation("work", 0).await;
    assert_eq!(started.visit, visit.id);
    assert_eq!(Some(started.key.operation.clone()), visit.operation);
    assert_eq!(session(&started), visit.session.as_ref().unwrap());
    assert_eq!(f.fake.starts().len(), 1);
    f.fake
        .complete(
            &started.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn lost_service_evidence_and_contradictory_never_started_proof_cannot_retry_a_command() {
    let code = "from adm import workflow, command, terminal, route\nworkflow('test','cmd',[command('cmd',['NEVER_EXECUTED']),terminal('done','Done','succeeded')],[route('cmd','exited_zero','done'),route('cmd','exited_nonzero','done'),route('cmd','launch_error','done')])";
    let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
    let command = f.operation("cmd", 0).await;
    let original_service = f.fake.clone();
    f.crash().await;
    f.fake = FakeExecutor::default();
    f.restart(Options::default()).await;
    let unknown = f
        .wait(|s| {
            matches!(s.view.state.phase, Phase::ReconciliationRequired)
                && !s.view.state.uncertain.is_empty()
        })
        .await;
    assert!(
        unknown
            .view
            .state
            .uncertain
            .contains_key(&command.key.operation)
    );
    assert!(f.fake.starts().is_empty());
    assert!(f.handle.control(Control::Resume).await.is_err());
    f.fake.register_run(f.header.run.clone());
    f.handle.control(Control::Reconcile).await.unwrap();
    f.wait(|s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
            && s.view
                .state
                .uncertain
                .values()
                .any(|r| r.contains("contradictory"))
    })
    .await;
    assert!(f.fake.starts().is_empty());
    assert_eq!(original_service.starts().len(), 1);
    assert!(f.stop().await.is_err());
    assert!(
        !RunStore::inspect(f.root.path(), &f.header.run)
            .await
            .unwrap()
            .state
            .clean_checkpoint
    );
}

#[tokio::test]
async fn restart_reconciles_every_unfinished_branch_before_releasing_known_successors() {
    let mut f = Fixture::start(frozen(PARALLEL), Options::default(), |_, _| {}).await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.crash().await;
    f.fake
        .set_evidence(
            &left.key,
            Evidence::Completed(Completion::Agent {
                outcome: "again".into(),
            }),
        )
        .unwrap();
    f.fake
        .set_evidence(
            &right.key,
            Evidence::Unknown("ambiguous remote state".into()),
        )
        .unwrap();
    f.restart(Options::default()).await;
    f.wait(|s| {
        matches!(s.view.state.phase, Phase::ReconciliationRequired)
            && s.view
                .state
                .visits
                .get(&left.visit)
                .is_some_and(|v| v.completion.is_some())
    })
    .await;
    assert_eq!(
        f.fake.starts().len(),
        2,
        "a known completion cannot bypass another branch's reconciliation barrier"
    );
    f.fake.set_evidence(&right.key, Evidence::Running).unwrap();
    f.handle.control(Control::Reconcile).await.unwrap();
    let next = f.operation("left", 1).await;
    assert_eq!(f.fake.reattachments().len(), 1);
    assert_eq!(f.fake.reattachments()[0].key, right.key);
    f.fake
        .complete(
            &next.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.fake
        .complete(
            &right.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn nested_partial_joins_and_unanswered_or_held_answers_survive_restart() {
    let code = r#"
from adm import workflow, fork, join, human, agent, terminal, route
workflow('test','outer',[fork('outer',['inner','other'],'outer_join'),fork('inner',['ask','worker'],'inner_join'),human('ask','Continue?',{'go':'Go'}),agent('worker','developer',['done']),agent('other','reviewer',['done']),join('inner_join','inner','after_inner'),agent('after_inner','developer',['done']),join('outer_join','outer','done'),terminal('done','Done','succeeded')],[route('ask','go','inner_join'),route('worker','done','inner_join'),route('other','done','outer_join'),route('after_inner','done','outer_join')])
"#;
    for answered_during_hold in [false, true] {
        let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
        let worker = f.operation("worker", 0).await;
        let other = f.operation("other", 0).await;
        f.fake
            .complete(
                &worker.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        f.fake
            .complete(
                &other.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        let partial = f
            .wait(|s| {
                matches!(s.view.state.phase, Phase::Waiting)
                    && s.view.state.rounds.len() == 2
                    && s.view.state.rounds.values().all(|r| r.arrived.len() == 1)
            })
            .await;
        let question = partial
            .view
            .state
            .questions
            .values()
            .next()
            .unwrap()
            .clone();
        if answered_during_hold {
            f.handle.control(Control::Pause).await.unwrap();
            f.handle
                .control(Control::Choice(answer(&f.header, &question, "go")))
                .await
                .unwrap();
        }
        f.stop().await.unwrap();
        f.restart(Options::default()).await;
        let restored = f
            .wait(|s| matches!(s.view.state.phase, Phase::Paused))
            .await;
        assert_eq!(restored.view.state.rounds, partial.view.state.rounds);
        let current = &restored.view.state.questions[&question.id];
        assert_eq!(current.visit, question.visit);
        assert_eq!(current.question, question.question);
        assert_eq!(
            current.answer,
            answered_during_hold.then(|| "go".to_string())
        );
        assert_eq!(f.fake.starts().len(), 2);
        f.handle.control(Control::Resume).await.unwrap();
        if !answered_during_hold {
            f.handle
                .control(Control::Choice(answer(&f.header, &question, "go")))
                .await
                .unwrap();
        }
        let after = f.operation("after_inner", 0).await;
        assert_eq!(
            f.fake.starts().len(),
            3,
            "completed siblings must not run again"
        );
        f.fake
            .complete(
                &after.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        assert!(
            f.handle
                .control(Control::Choice(answer(&f.header, &question, "go")))
                .await
                .is_err()
        );
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_completed_run_reopens_without_new_visits_operations_or_budget_changes() {
    let mut f = Fixture::start(budget(frozen(LOOP), 5), Options::default(), |fake, _| {
        fake.script(
            "work",
            [Evidence::Completed(Completion::Agent {
                outcome: "done".into(),
            })],
        )
    })
    .await;
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    let original = f.fake.starts()[0].clone();
    f.stop().await.unwrap();
    f.clock.advance(Duration::from_secs(1000)).unwrap();
    f.restart(Options::default()).await;
    let restored = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(restored.view.state.runtime, done.view.state.runtime);
    assert_eq!(
        restored.view.state.next_sequence,
        done.view.state.next_sequence
    );
    assert_eq!(restored.view.state.counters, done.view.state.counters);
    assert_eq!(restored.view.state.phase, done.view.state.phase);
    assert_eq!(f.fake.starts().len(), 1);
    assert!(f.fake.reattachments().is_empty());
    assert!(f.handle.control(Control::Resume).await.is_err());
    assert!(
        f.handle
            .observe(Observation {
                key: original.key,
                visit: original.visit,
                epoch: original.epoch,
                completion: Completion::Agent {
                    outcome: "done".into()
                }
            })
            .await
            .unwrap()
            .duplicate
    );
    assert_eq!(
        f.handle.status().view.state.revision,
        restored.view.state.revision
    );
    f.stop().await.unwrap();
}

#[tokio::test]
async fn receipt_commit_failures_never_acknowledge_or_release_successors_before_recovery() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
        let original = f.operation("work", 0).await;
        f.faults.next_transition("completion", fault);
        assert!(
            f.fake
                .complete(
                    &original.key,
                    Completion::Agent {
                        outcome: "again".into()
                    }
                )
                .await
                .is_err()
        );
        let failed = f.wait(|s| s.problem.is_some()).await;
        assert_eq!(f.fake.starts().len(), 1);
        assert!(!matches!(failed.view.state.phase, Phase::Completed { .. }));
        let stored = RunStore::inspect(f.root.path(), &f.header.run)
            .await
            .unwrap();
        assert_eq!(
            stored.state.counters.first().map_or(0, |c| c.count),
            u64::from(matches!(fault, CommitFault::AfterCommit))
        );
        assert!(f.stop().await.is_err());
        assert!(!f.fake.suspensions().is_empty());
        f.restart(Options::default()).await;
        let next = f.operation("work", 1).await;
        assert_ne!(next.visit, original.visit);
        assert_eq!(f.handle.status().view.state.counters[0].count, 1);
        assert_eq!(
            f.fake
                .starts()
                .iter()
                .filter(|r| r.key == original.key)
                .count(),
            1
        );
        assert!(
            f.handle
                .observe(Observation {
                    key: original.key,
                    visit: original.visit,
                    epoch: original.epoch,
                    completion: Completion::Agent {
                        outcome: "again".into()
                    }
                })
                .await
                .unwrap()
                .duplicate
        );
        assert_eq!(f.handle.status().view.state.counters[0].count, 1);
        f.fake
            .complete(
                &next.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn failed_quiescent_checkpoint_never_reports_a_durable_pause_and_reopen_uses_sqlite_truth() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
        let original = f.operation("work", 0).await;
        f.faults.next_transition("quiescent_checkpoint", fault);
        assert!(f.handle.control(Control::Pause).await.is_err());
        f.wait(|s| s.problem.is_some()).await;
        assert_eq!(
            f.fake.inspect(original.control()).await.unwrap(),
            Evidence::Suspended
        );
        let stored = RunStore::inspect(f.root.path(), &f.header.run)
            .await
            .unwrap();
        assert_eq!(
            matches!(stored.state.phase, Phase::Paused),
            matches!(fault, CommitFault::AfterCommit)
        );
        assert!(f.stop().await.is_err());
        f.restart(Options::default()).await;
        f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
            .await;
        assert_eq!(f.fake.starts().len(), 1);
        assert!(f.fake.reattachments().is_empty());
        f.handle.control(Control::Resume).await.unwrap();
        f.operation("work", 0).await;
        assert_eq!(
            session(f.fake.reattachments().last().unwrap()),
            session(&original)
        );
        f.fake
            .complete(
                &original.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn terminal_commit_failures_do_not_claim_completion_or_rerun_the_finished_operation() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
        let original = f.operation("work", 0).await;
        f.faults.next_transition("activation", fault);
        assert!(
            !f.fake
                .complete(
                    &original.key,
                    Completion::Agent {
                        outcome: "done".into()
                    }
                )
                .await
                .unwrap()
                .duplicate,
            "the receipt itself committed before the failed terminal step"
        );
        let failed = f.wait(|s| s.problem.is_some()).await;
        assert!(!matches!(failed.view.state.phase, Phase::Completed { .. }));
        let stored = RunStore::inspect(f.root.path(), &f.header.run)
            .await
            .unwrap();
        assert_eq!(
            matches!(stored.state.phase, Phase::Completed { .. }),
            matches!(fault, CommitFault::AfterCommit)
        );
        assert!(f.stop().await.is_err());
        f.restart(Options::default()).await;
        let done = f
            .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        assert_eq!(f.fake.starts().len(), 1);
        assert!(f.fake.reattachments().is_empty());
        let history = RunStore::history(
            f.root.path(),
            &f.header.run,
            done.view.state.revision,
            0,
            100,
        )
        .await
        .unwrap();
        assert_eq!(
            history.visits.iter().filter(|v| v.node == "done").count(),
            1
        );
        f.stop().await.unwrap();
    }
}

#[tokio::test]
async fn archived_ledger_references_columns_and_identity_high_water_fail_closed() {
    for corrupt in 0..3 {
        let mut f = Fixture::start(frozen(LOOP), Options::default(), |fake, _| {
            fake.script(
                "work",
                [Evidence::Completed(Completion::Agent {
                    outcome: "done".into(),
                })],
            )
        })
        .await;
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        f.stop().await.unwrap();
        let directory = std::fs::read_dir(f.root.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let db = rusqlite::Connection::open(directory.join("run.sqlite3")).unwrap();
        let (id, data): (String, Vec<u8>) = db
            .query_row(
                "SELECT id,data FROM visits WHERE operation IS NOT NULL LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut visit: Visit = serde_json::from_slice(&data).unwrap();
        match corrupt {
            0 => visit.session = Some(SessionId::new("session-999").unwrap()),
            1 => {
                visit.ancestry.push(RoundId::new("round-1").unwrap());
                visit.lineage.push(Branch {
                    fork: "missing".into(),
                    entry: "missing".into(),
                });
            }
            _ => {
                db.execute(
                    "UPDATE visits SET operation='operation-888' WHERE id=?",
                    [&id],
                )
                .unwrap();
            }
        }
        db.execute(
            "UPDATE visits SET data=? WHERE id=?",
            rusqlite::params![serde_json::to_vec(&visit).unwrap(), id],
        )
        .unwrap();
        drop(db);
        assert!(
            RunStore::inspect(f.root.path(), &f.header.run)
                .await
                .is_err()
        );
        assert!(
            RunStore::open(f.root.path(), &f.header.run, "project", "environment")
                .await
                .is_err()
        );
        assert_eq!(f.fake.starts().len(), 1);
    }
}

#[tokio::test]
async fn pause_preempts_stalled_reconciliation_inspection_but_waits_for_quiescence() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let work = f.operation("work", 0).await;
    f.fake.inspection_gate().close();
    f.handle.control(Control::Reconcile).await.unwrap();
    wait_for_port_calls(&f.handle, || !f.fake.inspections().is_empty()).await;
    let pause = tokio::spawn({
        let handle = f.handle.clone();
        async move { handle.control(Control::Pause).await }
    });
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping))
        .await;
    wait_for_port_calls(&f.handle, || !f.fake.suspensions().is_empty()).await;
    assert!(
        !pause.is_finished(),
        "aborting inspection is not proof of backend suspension"
    );
    f.clock.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(
        f.handle
            .control(Control::Tick)
            .await
            .unwrap()
            .state
            .runtime
            .consumed,
        Duration::from_secs(2)
    );
    // The first suspend returned Running. Its follow-up inspector must not be
    // repeatedly aborted by the stop barrier; it eventually supplies the proof.
    wait_for_port_calls(&f.handle, || f.fake.inspections().len() >= 2).await;
    assert_eq!(f.fake.suspensions(), vec![work.key.clone()]);
    f.fake.set_evidence(&work.key, Evidence::Suspended).unwrap();
    f.fake.inspection_gate().open();
    let paused = tokio::time::timeout(Duration::from_secs(5), pause)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(paused.state.phase, Phase::Paused));
    assert_eq!(
        paused.state.visits[&work.visit].status,
        VisitStatus::Suspended
    );
    assert_eq!(f.fake.starts().len(), 1);
    assert!(f.fake.reattachments().is_empty());
    f.stop().await.unwrap();
}

#[tokio::test]
async fn shutdown_preempts_inspection_rechecking_an_already_paused_visit() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
    let work = f.operation("work", 0).await;
    f.handle.control(Control::Pause).await.unwrap();
    f.fake.inspection_gate().close();
    f.handle.control(Control::Reconcile).await.unwrap();
    wait_for_port_calls(&f.handle, || !f.fake.inspections().is_empty()).await;
    let paused = f.stop().await.unwrap();
    assert!(matches!(paused.state.phase, Phase::Paused));
    assert_eq!(
        paused.state.visits[&work.visit].status,
        VisitStatus::Suspended
    );
    assert_eq!(f.fake.suspensions(), vec![work.key.clone(), work.key]);
    assert!(f.fake.reattachments().is_empty());
    assert_eq!(f.fake.starts().len(), 1);
}

#[tokio::test]
async fn runtime_expiry_preempts_stalled_inspection_and_keeps_the_handler_behind_quiescence() {
    let mut f = Fixture::start(frozen(RUNTIME_HANDLER), Options::default(), |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.fake.inspection_gate().close();
    f.handle.control(Control::Reconcile).await.unwrap();
    wait_for_port_calls(&f.handle, || f.fake.inspections().len() >= 2).await;
    f.clock.advance(Duration::from_secs(5)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    wait_for_port_calls(&f.handle, || f.fake.suspensions().len() >= 2).await;
    let stopping = f.handle.status();
    assert!(stopping.view.state.runtime.exhausted);
    assert!(!stopping.view.state.runtime.handler_started);
    assert!(stopping.view.state.questions.is_empty());
    f.fake.set_evidence(&left.key, Evidence::Suspended).unwrap();
    f.fake
        .set_evidence(&right.key, Evidence::Suspended)
        .unwrap();
    f.fake.inspection_gate().open();
    let handler = f
        .wait(|s| s.view.state.runtime.handler_started && !s.view.state.questions.is_empty())
        .await;
    assert_eq!(f.fake.suspensions().len(), 2);
    assert_eq!(f.fake.starts().len(), 2);
    let question = handler
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    f.handle
        .control(Control::Choice(answer(&f.header, &question, "stop")))
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}

#[tokio::test]
async fn storage_failure_preempts_both_recovery_and_stop_inspectors_for_best_effort_suspension() {
    for already_stopping in [false, true] {
        let mut f = Fixture::start(frozen(LOOP), Options::default(), |fake, _| {
            fake.delay_cancellation(already_stopping)
        })
        .await;
        let work = f.operation("work", 0).await;
        f.fake.inspection_gate().close();
        let pause = if already_stopping {
            Some(tokio::spawn({
                let handle = f.handle.clone();
                async move { handle.control(Control::Pause).await }
            }))
        } else {
            f.handle.control(Control::Reconcile).await.unwrap();
            None
        };
        wait_for_port_calls(&f.handle, || !f.fake.inspections().is_empty()).await;
        if already_stopping {
            assert_eq!(f.fake.suspensions().len(), 1);
            f.faults
                .next_transition("clock_checkpoint", CommitFault::Before);
            f.clock.advance(Duration::from_secs(1)).unwrap();
            assert!(f.handle.control(Control::Tick).await.is_err());
        } else {
            f.faults
                .next_transition("pause_requested", CommitFault::Before);
            assert!(f.handle.control(Control::Pause).await.is_err());
        }
        f.wait(|s| s.problem.is_some()).await;
        if let Some(pause) = pause {
            assert!(pause.await.unwrap().is_err());
        }
        // No grace-time advance: shutdown must reach a suspension attempt,
        // rather than timing out and dropping the inspector without one.
        assert!(f.stop().await.is_err());
        assert_eq!(
            f.fake.suspensions().len(),
            if already_stopping { 2 } else { 1 }
        );
        assert!(f.fake.suspensions().iter().all(|key| key == &work.key));
        assert!(
            !RunStore::inspect(f.root.path(), &f.header.run)
                .await
                .unwrap()
                .state
                .clean_checkpoint
        );
        assert_eq!(f.fake.starts().len(), 1);
        assert!(f.fake.reattachments().is_empty());
    }
}

#[tokio::test]
async fn automatic_cap_pause_survives_repeated_crashes_during_reconciliation_without_reattachment()
{
    let code = PARALLEL.replace(
        "route('left','again','left')",
        "route('left','again','left',max_traversals=1)",
    );
    let mut f = Fixture::start(frozen(&code), Options::default(), |_, _| {}).await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let left = f.operation("left", 1).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let paused = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert!(!paused.view.state.administrative_hold);
    assert!(f.handle.control(Control::Resume).await.is_err());
    let counters = paused.view.state.counters.clone();
    let rounds = paused.view.state.rounds.clone();
    let visit = paused.view.state.visits[&right.visit].clone();
    f.fake.inspection_gate().close();
    f.handle.control(Control::Reconcile).await.unwrap();
    for _ in 0..3 {
        f.raw_wait(|s| matches!(s.view.state.phase, Phase::Reconciling))
            .await;
        assert!(f.handle.status().view.state.runtime.clock_paused);
        f.crash().await;
        f.restart(Options::default()).await;
    }
    f.fake.inspection_gate().open();
    let restored = f
        .wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(restored.view.state.counters, counters);
    assert_eq!(restored.view.state.rounds, rounds);
    assert_eq!(restored.view.state.visits[&right.visit], visit);
    assert_eq!(
        restored.view.state.next_sequence,
        paused.view.state.next_sequence
    );
    assert!(
        f.fake.reattachments().is_empty(),
        "reconciliation must not implicitly resume a capped run"
    );
    assert_eq!(f.fake.starts().len(), 3);
    assert!(f.handle.control(Control::Resume).await.is_err());
    f.stop().await.unwrap();
}

#[tokio::test]
async fn reconciliation_during_a_cap_stop_cannot_reattach_the_running_sibling() {
    let code = PARALLEL.replace(
        "route('left','again','left')",
        "route('left','again','left',max_traversals=1)",
    );
    let mut f = Fixture::start(frozen(&code), Options::default(), |fake, _| {
        fake.delay_cancellation(true)
    })
    .await;
    let left = f.operation("left", 0).await;
    let right = f.operation("right", 0).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let left = f.operation("left", 1).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Stopping))
        .await;
    wait_for_port_calls(&f.handle, || !f.fake.suspensions().is_empty()).await;
    f.handle.control(Control::Reconcile).await.unwrap();
    wait_for_port_calls(&f.handle, || f.fake.suspensions().len() >= 2).await;
    assert!(f.fake.reattachments().is_empty());
    f.fake
        .set_evidence(&right.key, Evidence::Suspended)
        .unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert!(f.handle.control(Control::Resume).await.is_err());
    f.stop().await.unwrap();
}

const ACCEPTANCE: &str = r#"
from adm import workflow, agent, command, human, fork, join, terminal, route
workflow('acceptance','select',[
 agent('select','coordinator',['work','finished']),
 fork('parallel',['build','check','review'],'joined'),
 agent('build','developer',['again','ready'],context='task',session='reuse_task'),
 command('check',['NEVER_EXECUTED'],context='task'),
 human('review','Review current task',{'go':'Go'},context='task'),
 join('joined','parallel','advance'),
 agent('advance','coordinator',['done'],context='task'),
 human('limit','Budget spent',{'stop':'Stop'}),
 terminal('done','Done','succeeded'),terminal('limited','Limited','blocked')
],[route('select','work','parallel'),route('select','finished','done'),
 route('build','again','build',max_traversals=3),route('build','ready','joined'),
 route('check','exited_zero','joined'),route('check','exited_nonzero','joined'),route('check','launch_error','joined'),
 route('review','go','joined'),route('advance','done','select',max_traversals=2,limit_scope='proposal'),route('limit','stop','limited')
],max_runtime_seconds=5,on_runtime_limit='limit')
"#;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boundary {
    Uninterrupted,
    Intent,
    Started,
    Receipt,
    Join,
    Pause,
    Handler,
}
#[derive(Debug, PartialEq)]
struct LogicalTrace {
    visits: Vec<Visit>,
    counters: Vec<agentic_delivery_manager::decisions::CounterRecord>,
    sessions: Vec<SessionBinding>,
    runtime: Runtime,
    phase: Phase,
    next_sequence: u64,
    starts: Vec<DispatchRequest>,
}
async fn clean_replacement(f: &mut Fixture) {
    let consumed = f.handle.status().view.state.runtime.consumed;
    f.stop().await.unwrap();
    f.clock.advance(Duration::from_secs(1000)).unwrap();
    f.restart(Options::default()).await;
    f.wait(|s| matches!(s.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(f.handle.status().view.state.runtime.consumed, consumed);
    f.handle.control(Control::Resume).await.unwrap();
}
async fn acceptance_trace(boundary: Boundary) -> LogicalTrace {
    let mut f = Fixture::start(frozen(ACCEPTANCE), Options::default(), |fake, _| {
        if boundary == Boundary::Intent {
            fake.start_gate().close();
        }
    })
    .await;
    if boundary == Boundary::Intent {
        f.wait(|s| {
            s.view
                .state
                .visits
                .values()
                .any(|v| v.node == "select" && v.status == VisitStatus::Intent)
        })
        .await;
        f.crash().await;
        f.fake.start_gate().open();
        f.restart(Options::default()).await;
    }
    for (iteration, task) in ["task-a", "task-b"].into_iter().enumerate() {
        for entry in ["build", "check", "review"] {
            f.contexts.bind(
                entry,
                vec![Branch {
                    fork: "parallel".into(),
                    entry: entry.into(),
                }],
                Some(TaskId::new(task).unwrap()),
            );
        }
        f.contexts.bind("advance", vec![], None);
        let select = f.operation("select", iteration).await;
        f.fake
            .complete(
                &select.key,
                Completion::Agent {
                    outcome: "work".into(),
                },
            )
            .await
            .unwrap();
        let build = f.operation("build", iteration * 2).await;
        let check = f.operation("check", iteration).await;
        let active = f.wait(|s| !s.view.state.questions.is_empty()).await;
        let review = active.view.state.questions.values().next().unwrap().clone();
        if iteration == 0 && boundary == Boundary::Started {
            f.crash().await;
            f.restart(Options::default()).await;
            f.operation("build", 0).await;
        }
        f.clock
            .advance(Duration::from_secs(if iteration == 0 { 2 } else { 1 }))
            .unwrap();
        f.handle.control(Control::Tick).await.unwrap();
        if iteration == 0 && boundary == Boundary::Receipt {
            f.faults.next_transition("activation", CommitFault::Before);
        }
        f.fake
            .complete(
                &build.key,
                Completion::Agent {
                    outcome: "again".into(),
                },
            )
            .await
            .unwrap();
        if iteration == 0 && boundary == Boundary::Receipt {
            f.wait(|s| s.problem.is_some()).await;
            assert!(f.stop().await.is_err());
            f.restart(Options::default()).await;
        }
        let rework = f.operation("build", iteration * 2 + 1).await;
        assert_eq!(session(&build), session(&rework));
        f.fake
            .complete(&check.key, Completion::Command { exit: Some(0) })
            .await
            .unwrap();
        f.wait(|s| s.view.state.rounds.values().any(|r| r.arrived.len() == 1))
            .await;
        if iteration == 0 && boundary == Boundary::Pause {
            clean_replacement(&mut f).await;
            f.operation("build", 1).await;
        }
        assert!(
            f.handle
                .status()
                .view
                .state
                .questions
                .contains_key(&review.id)
        );
        f.handle
            .control(Control::Choice(answer(&f.header, &review, "go")))
            .await
            .unwrap();
        f.wait(|s| s.view.state.rounds.values().any(|r| r.arrived.len() == 2))
            .await;
        f.fake
            .complete(
                &rework.key,
                Completion::Agent {
                    outcome: "ready".into(),
                },
            )
            .await
            .unwrap();
        f.wait(|s| {
            s.view
                .state
                .tokens
                .values()
                .any(|t| t.node == "advance" && t.position == TokenPosition::NeedsContext)
        })
        .await;
        if iteration == 0 && boundary == Boundary::Join {
            clean_replacement(&mut f).await;
        }
        f.contexts
            .bind("advance", vec![], Some(TaskId::new(task).unwrap()));
        f.handle.control(Control::Tick).await.unwrap();
        let advance = f.operation("advance", iteration).await;
        assert_eq!(advance.context.task.as_ref().unwrap().as_str(), task);
        f.fake
            .complete(
                &advance.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
    }
    f.operation("select", 2).await;
    f.clock.advance(Duration::from_secs(2)).unwrap();
    f.handle.control(Control::Tick).await.unwrap();
    let handler = f
        .wait(|s| s.view.state.runtime.handler_started && !s.view.state.questions.is_empty())
        .await;
    let question = handler
        .view
        .state
        .questions
        .values()
        .next()
        .unwrap()
        .clone();
    if boundary == Boundary::Handler {
        clean_replacement(&mut f).await;
    }
    assert!(
        f.handle
            .status()
            .view
            .state
            .questions
            .contains_key(&question.id)
    );
    f.handle
        .control(Control::Choice(answer(&f.header, &question, "stop")))
        .await
        .unwrap();
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(done.view.state.runtime.consumed, Duration::from_secs(5));
    assert_eq!(
        done.view.state.phase,
        Phase::Completed {
            result: agentic_delivery_manager::model::TerminalResult::Blocked
        }
    );
    assert_eq!(done.view.state.counters.len(), 3);
    assert_eq!(
        done.view
            .state
            .counters
            .iter()
            .filter(|c| c.source == "build" && c.count == 1)
            .count(),
        2
    );
    assert_eq!(
        done.view
            .state
            .counters
            .iter()
            .find(|c| c.source == "advance")
            .unwrap()
            .count,
        2
    );
    let mut runtime = done.view.state.runtime.clone();
    assert_eq!(
        runtime.unmeasured_tail,
        matches!(
            boundary,
            Boundary::Intent | Boundary::Started | Boundary::Receipt
        )
    );
    runtime.unmeasured_tail = false; // uncertainty is disclosed separately, never treated as a reset budget
    let history = RunStore::history(
        f.root.path(),
        &f.header.run,
        done.view.state.revision,
        0,
        1000,
    )
    .await
    .unwrap();
    let mut starts = f.fake.starts();
    for request in &mut starts {
        request.epoch = 0;
    }
    starts.sort_by(|a, b| a.visit.cmp(&b.visit));
    let trace = LogicalTrace {
        visits: history.visits,
        counters: done.view.state.counters,
        sessions: done.view.state.sessions,
        runtime,
        phase: done.view.state.phase,
        next_sequence: done.view.state.next_sequence,
        starts,
    };
    f.stop().await.unwrap();
    trace
}
#[tokio::test]
async fn integrated_task_parallel_human_limit_and_runtime_traces_match_at_six_restart_boundaries() {
    let uninterrupted = acceptance_trace(Boundary::Uninterrupted).await;
    for boundary in [
        Boundary::Intent,
        Boundary::Started,
        Boundary::Receipt,
        Boundary::Join,
        Boundary::Pause,
        Boundary::Handler,
    ] {
        assert_eq!(
            acceptance_trace(boundary).await,
            uninterrupted,
            "boundary {boundary:?}"
        );
    }
}

#[tokio::test]
async fn terminal_only_and_frozen_graph_execution_need_no_python_or_adapter() {
    let mut header = frozen(
        "from adm import workflow, terminal\nworkflow('test','done',[terminal('done','Done','succeeded')],[])",
    );
    Arc::make_mut(&mut header.factory).sources.clear();
    Arc::make_mut(&mut header.factory).declaration_api = "this is not Python".into();
    header.fingerprint = header.factory.fingerprint().unwrap();
    let mut f = Fixture::start(header, Options::default(), |_, _| {}).await;
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert!(f.fake.starts().is_empty());
    assert_eq!(f.clock.now(), Duration::ZERO);
    let history = RunStore::history(
        f.root.path(),
        &f.header.run,
        done.view.state.revision,
        0,
        100,
    )
    .await
    .unwrap();
    assert_eq!(history.visits.len(), 1);
    assert_eq!(history.visits[0].node, "done");
    f.stop().await.unwrap();
}
#[tokio::test]
async fn mechanical_command_results_take_only_the_declared_routes() {
    let code = r#"
from adm import workflow, command, terminal, route
workflow('test','cmd',[command('cmd',['NEVER_EXECUTED']),terminal('zero','User-defined blocked result','blocked'),terminal('nonzero','Failed','failed'),terminal('launch','Blocked','blocked')],[route('cmd','exited_zero','zero'),route('cmd','exited_nonzero','nonzero'),route('cmd','launch_error','launch')])
"#;
    for (exit, result) in [
        (
            Some(0),
            agentic_delivery_manager::model::TerminalResult::Blocked,
        ),
        (
            Some(7),
            agentic_delivery_manager::model::TerminalResult::Failed,
        ),
        (
            None,
            agentic_delivery_manager::model::TerminalResult::Blocked,
        ),
    ] {
        let mut f = Fixture::start(frozen(code), Options::default(), |fake, _| {
            fake.script("cmd", [Evidence::Completed(Completion::Command { exit })])
        })
        .await;
        let done = f
            .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        assert_eq!(done.view.state.phase, Phase::Completed { result });
        assert_eq!(f.fake.starts().len(), 1);
        let history = RunStore::history(
            f.root.path(),
            &f.header.run,
            done.view.state.revision,
            0,
            100,
        )
        .await
        .unwrap();
        assert_eq!(
            history
                .visits
                .iter()
                .find(|v| v.node == "cmd")
                .unwrap()
                .completion,
            Some(Completion::Command { exit })
        );
        f.stop().await.unwrap();
    }
}
#[tokio::test]
async fn visits_are_new_but_duplicate_receipts_do_not_repeat_routes_or_counters() {
    let mut f = Fixture::start(frozen(LOOP), Options::default(), |_, _| {}).await;
    let first = f.operation("work", 0).await;
    let receipt = Completion::Agent {
        outcome: "again".into(),
    };
    let ack = f.fake.complete(&first.key, receipt.clone()).await.unwrap();
    assert!(!ack.duplicate);
    let second = f.operation("work", 1).await;
    assert_ne!(first.visit, second.visit);
    assert_ne!(first.key, second.key);
    if let (RequestKind::Agent { session: a, .. }, RequestKind::Agent { session: b, .. }) =
        (&first.kind, &second.kind)
    {
        assert_ne!(a, b);
    } else {
        panic!()
    }
    let duplicate = Observation {
        key: first.key.clone(),
        visit: first.visit.clone(),
        epoch: first.epoch,
        completion: receipt,
    };
    assert!(f.handle.observe(duplicate.clone()).await.unwrap().duplicate);
    let mut conflict = duplicate;
    conflict.completion = Completion::Agent {
        outcome: "done".into(),
    };
    assert!(f.handle.observe(conflict).await.is_err());
    let mut foreign = Observation {
        key: second.key.clone(),
        visit: second.visit.clone(),
        epoch: second.epoch,
        completion: Completion::Agent {
            outcome: "done".into(),
        },
    };
    foreign.epoch += 1;
    assert!(f.handle.observe(foreign.clone()).await.is_err());
    foreign.epoch = second.epoch;
    foreign.completion = Completion::Agent {
        outcome: "undeclared".into(),
    };
    assert!(f.handle.observe(foreign).await.is_err());
    assert_eq!(f.handle.status().view.state.counters[0].count, 1);
    f.fake
        .complete(
            &second.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let done = f
        .wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    assert_eq!(done.view.state.counters[0].count, 1);
    assert_eq!(f.fake.starts().len(), 2);
    f.stop().await.unwrap();
}
#[tokio::test]
async fn failed_intent_commit_never_releases_an_adapter_start() {
    let code = "from adm import workflow, agent, terminal, route\nworkflow('test','work',[agent('work','developer',['done'],context='task'),terminal('done','Done','succeeded')],[route('work','done','done')])";
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let mut f = Fixture::start(frozen(code), Options::default(), |_, _| {}).await;
        f.wait(|s| {
            matches!(s.view.state.phase, Phase::Waiting)
                && s.view
                    .state
                    .tokens
                    .values()
                    .any(|t| t.position == TokenPosition::NeedsContext)
        })
        .await;
        f.faults.next_transition("activation", fault);
        f.contexts
            .bind("work", vec![], Some(TaskId::new("task").unwrap()));
        let _ = f.handle.control(Control::Tick).await;
        f.wait(|s| s.problem.is_some()).await;
        assert!(f.fake.starts().is_empty());
        let stored = RunStore::inspect(f.root.path(), &f.header.run)
            .await
            .unwrap();
        assert_eq!(
            stored.state.visits.len(),
            usize::from(matches!(fault, CommitFault::AfterCommit))
        );
        let intent = stored.state.visits.values().next().cloned();
        assert!(f.stop().await.is_err());
        f.restart(Options::default()).await;
        let work = f.operation("work", 0).await;
        if let Some(intent) = intent {
            assert_eq!(intent.id, work.visit);
            assert_eq!(intent.operation, Some(work.key.operation.clone()));
        }
        assert_eq!(f.fake.starts().len(), 1);
        f.fake
            .complete(
                &work.key,
                Completion::Agent {
                    outcome: "done".into(),
                },
            )
            .await
            .unwrap();
        f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
            .await;
        f.stop().await.unwrap();
    }
}
#[tokio::test]
async fn bounded_capacity_remains_responsive_and_round_robin_prevents_branch_starvation() {
    let options = Options {
        max_in_flight: 1,
        event_capacity: 1,
        ..Options::default()
    };
    let mut f = Fixture::start(frozen(PARALLEL), options, |_, _| {}).await;
    let left = f.operation("left", 0).await;
    assert_eq!(f.fake.starts().len(), 1);
    tokio::time::timeout(Duration::from_secs(1), f.handle.control(Control::Tick))
        .await
        .unwrap()
        .unwrap();
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "again".into(),
            },
        )
        .await
        .unwrap();
    let right = f.operation("right", 0).await;
    assert_eq!(
        f.fake.starts().len(),
        2,
        "ready sibling must run before revisiting a looping branch"
    );
    f.fake
        .complete(
            &right.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    let left = f.operation("left", 1).await;
    f.fake
        .complete(
            &left.key,
            Completion::Agent {
                outcome: "done".into(),
            },
        )
        .await
        .unwrap();
    f.wait(|s| matches!(s.view.state.phase, Phase::Completed { .. }))
        .await;
    f.stop().await.unwrap();
}
