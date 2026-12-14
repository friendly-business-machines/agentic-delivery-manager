#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "support/live_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{
        human::HumanGateway,
        inputs::InputState,
        ledger::{OperationRecord, OperationStage},
    },
    decisions::CounterRecord,
    model::*,
    run_store::{CommitFault, RunStore},
    runner::{Options, fakes::FakeContexts, ports::*, records::*},
};
use fixture::Live;
use std::{collections::BTreeMap, path::Path, sync::atomic::Ordering, time::Duration};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boundary {
    None,
    Intent,
    Acceptance,
    Receipt,
    Join,
    Pause,
    Handler,
}
fn graph(_: &Path, binary: &Path) -> (Workflow, FakeContexts) {
    let agent = |id: &str, reuse: bool| Node::Agent {
        id: id.into(),
        agent: "coordinator".into(),
        outcomes: vec!["done".into()],
        context: Context::Task,
        session: if reuse {
            SessionPolicy::ReuseTask
        } else {
            SessionPolicy::Fresh
        },
    };
    let route =
        |source: &str, outcome: &str, target: &str, max: Option<u64>, scope: Option<Context>| {
            Route {
                source: source.into(),
                outcome: outcome.into(),
                target: target.into(),
                max_traversals: max,
                limit_scope: scope,
                on_limit: None,
            }
        };
    let workflow = Workflow {
        id: "integrated".into(),
        entry: "select".into(),
        nodes: vec![
            agent("select", false),
            Node::Fork {
                id: "parallel".into(),
                branches: vec!["build".into(), "check".into(), "review".into()],
                join: "joined".into(),
            },
            agent("build", true),
            agent("rework", true),
            Node::Command {
                id: "check".into(),
                argv: vec![
                    binary.to_str().unwrap().into(),
                    "--command".into(),
                    "wait-exit".into(),
                    "command-ready".into(),
                    "command-release".into(),
                ],
                context: Context::Task,
            },
            Node::Human {
                id: "review".into(),
                question: "Review current explicit task".into(),
                choices: [("go".into(), "Go".into())].into(),
                context: Context::Task,
            },
            Node::Join {
                id: "joined".into(),
                fork: "parallel".into(),
                next: "advance".into(),
            },
            agent("advance", false),
            Node::Human {
                id: "budget".into(),
                question: "Measured budget spent".into(),
                choices: [("stop".into(), "Stop".into())].into(),
                context: Context::Proposal,
            },
            Node::Terminal {
                id: "limited".into(),
                label: "Limited".into(),
                result: TerminalResult::Blocked,
            },
        ],
        routes: vec![
            route("select", "done", "parallel", None, None),
            route("build", "done", "rework", Some(1), Some(Context::Task)),
            route("rework", "done", "joined", Some(1), Some(Context::Task)),
            route("check", "exited_zero", "joined", None, None),
            route("check", "exited_nonzero", "joined", None, None),
            route("check", "launch_error", "joined", None, None),
            route("review", "go", "joined", None, None),
            route(
                "advance",
                "done",
                "select",
                Some(2),
                Some(Context::Proposal),
            ),
            route("budget", "stop", "limited", None, None),
        ],
        max_runtime_seconds: Some(5),
        count_human_wait: false,
        on_runtime_limit: Some("budget".into()),
        triggers: vec![],
        backlog: None,
    };
    let contexts = FakeContexts::default();
    contexts.bind("select", vec![], Some(TaskId::new("task-a").unwrap()));
    contexts.bind("advance", vec![], None);
    (workflow, contexts)
}
async fn history(t: &Live) -> Vec<Visit> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let view = RunStore::inspect(t.root.path(), &t.header.run)
                .await
                .unwrap();
            if let Ok(page) =
                RunStore::history(t.root.path(), &t.header.run, view.state.revision, 0, 1000).await
            {
                break page.visits;
            }
        }
    })
    .await
    .unwrap()
}
async fn admitted(t: &Live, node: &str, index: usize) -> OperationRecord {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(
                t.handle.status().problem.is_none(),
                "{:?}",
                t.handle.status().problem
            );
            let visits = history(t).await;
            if let Some(visit) = visits.iter().filter(|visit| visit.node == node).nth(index)
                && let Some(operation) = &visit.operation
                && let Some(record) = t
                    .journal
                    .snapshot()
                    .await
                    .unwrap()
                    .operations
                    .get(operation)
                    .cloned()
                && matches!(record.stage, OperationStage::Running)
                && (!matches!(t.header.graph().node(node).unwrap(), Node::Agent { .. })
                    || record.current_input().is_some_and(|input| {
                        matches!(input.state, InputState::Accepted { .. })
                    }))
            {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_|panic!("admission deadline {node}[{index}] phase {:?}, uncertain {:?}, pause {:?}, hold {}, runtime {:?}, counters {:?}",t.handle.status().view.state.phase,t.handle.status().view.state.uncertain,t.handle.status().view.state.pause_reason,t.handle.status().view.state.administrative_hold,t.handle.status().view.state.runtime,t.handle.status().view.state.counters))
}
async fn finished(t: &Live, node: &str, index: usize) -> Visit {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(
                t.handle.status().problem.is_none(),
                "{:?}",
                t.handle.status().problem
            );
            if let Some(visit) = history(t)
                .await
                .into_iter()
                .filter(|visit| visit.node == node)
                .nth(index)
                && visit.completion.is_some()
            {
                break visit;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap()
}
fn release(t: &Live, node: &str) {
    std::fs::write(
        t.scope.root.join(format!("release-{node}")),
        b"explicit test release",
    )
    .unwrap();
}
async fn clean_replacement(t: &mut Live) {
    let consumed = t.handle.status().view.state.runtime.consumed;
    let effects = t.scope.launches.lock().unwrap().len();
    t.restart_gap(false, Duration::from_secs(1000)).await;
    t.wait(|status| status.ready && matches!(status.view.state.phase, Phase::Paused))
        .await;
    assert_eq!(t.handle.status().view.state.runtime.consumed, consumed);
    assert_eq!(
        t.scope.launches.lock().unwrap().len(),
        effects,
        "reconciliation is not resume"
    );
    t.handle.control(Control::Resume).await.unwrap();
}
#[derive(Debug, PartialEq)]
struct Trace {
    visits: Vec<Visit>,
    rounds: Vec<Round>,
    counters: Vec<CounterRecord>,
    sessions: Vec<SessionBinding>,
    runtime: Runtime,
    phase: Phase,
    next: u64,
    admissions: Vec<(
        OperationId,
        VisitId,
        Option<agentic_delivery_manager::adapters::contracts::Sha256Digest>,
        Option<String>,
    )>,
}
async fn trace(boundary: Boundary) -> Trace {
    eprintln!("integrated boundary {boundary:?}");
    let mut t = Live::with_hook(graph, Options::default(), 1024 * 1024, |scope| {
        *scope.mode.lock().unwrap() = "driver-gated".into();
        if boundary == Boundary::Intent {
            scope.prepare_gate.send_replace(false);
        }
    })
    .await;
    if boundary == Boundary::Intent {
        tokio::time::timeout(Duration::from_secs(10), async {
            while t.scope.preparations.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(t.scope.launches.lock().unwrap().is_empty());
        t.restart(true).await;
        t.scope.prepare_gate.send_replace(true);
    }
    for (iteration, task) in ["task-a", "task-b"].into_iter().enumerate() {
        for entry in ["build", "rework", "check", "review"] {
            let branch = if entry == "rework" { "build" } else { entry };
            t.contexts.bind(
                entry,
                vec![Branch {
                    fork: "parallel".into(),
                    entry: branch.into(),
                }],
                Some(TaskId::new(task).unwrap()),
            );
        }
        t.contexts.bind("advance", vec![], None);
        t.contexts
            .bind("select", vec![], Some(TaskId::new(task).unwrap()));
        t.handle.control(Control::Tick).await.unwrap();
        admitted(&t, "select", iteration).await;
        release(&t, "select");
        finished(&t, "select", iteration).await;
        let build = admitted(&t, "build", iteration).await;
        let check = admitted(&t, "check", iteration).await;
        let question = t
            .wait(|status| {
                status
                    .view
                    .state
                    .questions
                    .values()
                    .any(|question| question.question == "Review current explicit task")
            })
            .await
            .view
            .state
            .questions
            .values()
            .find(|question| question.question == "Review current explicit task")
            .unwrap()
            .clone();
        if iteration == 0 && boundary == Boundary::Acceptance {
            let native = build.native.clone();
            t.restart(true).await;
            let restored = admitted(&t, "build", 0).await;
            assert_eq!(restored.native, native);
            assert!(build.binding.same_payload(&restored.binding));
        }
        t.clock
            .advance(Duration::from_secs(if iteration == 0 { 2 } else { 1 }))
            .unwrap();
        t.handle.control(Control::Tick).await.unwrap();
        release(&t, "build");
        finished(&t, "build", iteration).await;
        let rework = admitted(&t, "rework", iteration).await;
        assert_eq!(
            build.pi_session.as_ref().unwrap().plan.native_id,
            rework.pi_session.as_ref().unwrap().plan.native_id
        );
        std::fs::write(t.cwd.join("command-release"), b"exit original command").unwrap();
        finished(&t, "check", iteration).await;
        assert_eq!(
            t.journal.snapshot().await.unwrap().operations[&check.binding.key().operation].native,
            check.native
        );
        if iteration == 0 && boundary == Boundary::Receipt {
            t.faults.next_transition("completion", CommitFault::Before);
            release(&t, "rework");
            t.wait(|status| status.problem.is_some()).await;
            t.restart(true).await;
            finished(&t, "rework", iteration).await;
        } else {
            release(&t, "rework");
            finished(&t, "rework", iteration).await;
        }
        t.wait(|status| {
            status
                .view
                .state
                .rounds
                .values()
                .any(|round| round.arrived.len() == 2)
        })
        .await;
        if iteration == 0 && boundary == Boundary::Pause {
            clean_replacement(&mut t).await;
        }
        let gateway = HumanGateway::new(t.handle.clone());
        let pending = gateway
            .pending()
            .questions
            .into_iter()
            .find(|pending| pending.question == question.id)
            .unwrap();
        assert_eq!(pending.context.task.as_ref().unwrap().as_str(), task);
        gateway
            .submit(Some(pending.answer("go").unwrap()))
            .await
            .unwrap();
        drop(gateway);
        t.wait(|status| {
            status.view.state.tokens.values().any(|token| {
                token.node == "advance" && token.position == TokenPosition::NeedsContext
            })
        })
        .await;
        if iteration == 0 && boundary == Boundary::Join {
            clean_replacement(&mut t).await;
        }
        t.contexts.bind("select", vec![], None);
        t.contexts
            .bind("advance", vec![], Some(TaskId::new(task).unwrap()));
        t.handle.control(Control::Tick).await.unwrap();
        admitted(&t, "advance", iteration).await;
        release(&t, "advance");
        let advance = finished(&t, "advance", iteration).await;
        assert_eq!(advance.context.task.as_ref().unwrap().as_str(), task);
        t.wait(|status| {
            status.view.state.tokens.values().any(|token| {
                token.node == "select" && token.position == TokenPosition::NeedsContext
            })
        })
        .await;
    }
    t.clock.advance(Duration::from_secs(2)).unwrap();
    t.handle.control(Control::Tick).await.unwrap();
    t.wait(|status| {
        status.view.state.runtime.handler_started && !status.view.state.questions.is_empty()
    })
    .await;
    let handler = HumanGateway::new(t.handle.clone()).pending().questions[0].clone();
    if boundary == Boundary::Handler {
        clean_replacement(&mut t).await;
    }
    HumanGateway::new(t.handle.clone())
        .submit(Some(handler.answer("stop").unwrap()))
        .await
        .unwrap();
    let status = t.completed().await;
    assert_eq!(
        status.view.state.phase,
        Phase::Completed {
            result: TerminalResult::Blocked
        }
    );
    assert_eq!(status.view.state.runtime.consumed, Duration::from_secs(5));
    assert!(status.view.state.runtime.exhausted && status.view.state.runtime.handler_started);
    let snapshot = t.journal.snapshot().await.unwrap();
    let effects = t.scope.launches.lock().unwrap().clone();
    assert_eq!(effects.len(), 10);
    assert_eq!(snapshot.operations.len(), 10);
    let mut counts = BTreeMap::new();
    for effect in effects {
        *counts.entry(effect.operation.operation).or_insert(0) += 1;
    }
    assert!(
        counts.values().all(|count| *count == 1),
        "original effect admissions must never replay"
    );
    let visits = history(&t).await;
    let rounds = {
        let db = rusqlite::Connection::open_with_flags(
            t.journal.directory().join("run.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let mut query = db.prepare("SELECT data FROM rounds ORDER BY id").unwrap();
        query
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|row| serde_json::from_slice::<Round>(&row.unwrap()).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(rounds.len(), 2);
    assert!(
        rounds
            .iter()
            .all(|round| round.arrived.len() == 3 && !round.abandoned)
    );
    let mut admissions = snapshot
        .operations
        .values()
        .map(|record| {
            assert!(record.continuations.is_empty());
            (
                record.binding.key().operation.clone(),
                record.binding.visit().clone(),
                record.current_input().map(|input| input.payload.clone()),
                record
                    .pi_session
                    .as_ref()
                    .map(|session| session.plan.native_id.clone()),
            )
        })
        .collect::<Vec<_>>();
    admissions.sort_by(|a, b| a.1.cmp(&b.1));
    let mut runtime = status.view.state.runtime.clone();
    assert_eq!(
        runtime.unmeasured_tail,
        matches!(
            boundary,
            Boundary::Intent | Boundary::Acceptance | Boundary::Receipt
        )
    );
    runtime.unmeasured_tail = false;
    let trace = Trace {
        visits,
        rounds,
        counters: status.view.state.counters,
        sessions: status.view.state.sessions,
        runtime,
        phase: status.view.state.phase,
        next: status.view.state.next_sequence,
        admissions,
    };
    t.close(true).await;
    trace
}
#[tokio::test]
async fn real_pi_command_human_task_join_limit_traces_match_at_six_replacement_boundaries() {
    let expected = trace(Boundary::None).await;
    for boundary in [
        Boundary::Intent,
        Boundary::Acceptance,
        Boundary::Receipt,
        Boundary::Join,
        Boundary::Pause,
        Boundary::Handler,
    ] {
        assert_eq!(trace(boundary).await, expected, "boundary {boundary:?}");
    }
}
