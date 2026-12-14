#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "support/live_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{human::HumanGateway, ledger::OperationStage},
    model::*,
    run_store::RunStore,
    runner::{Options, fakes::FakeContexts, ports::*, records::*},
};
use fixture::Live;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
fn agent(id: &str, context: Context, session: SessionPolicy) -> Node {
    Node::Agent {
        id: id.into(),
        agent: "coordinator".into(),
        outcomes: vec!["done".into()],
        context,
        session,
    }
}
fn route(source: &str, outcome: &str, target: &str) -> Route {
    Route {
        source: source.into(),
        outcome: outcome.into(),
        target: target.into(),
        max_traversals: None,
        limit_scope: None,
        on_limit: None,
    }
}
fn terminal() -> Node {
    Node::Terminal {
        id: "done".into(),
        label: "Done".into(),
        result: TerminalResult::Succeeded,
    }
}
fn base(nodes: Vec<Node>, routes: Vec<Route>, entry: &str) -> Workflow {
    Workflow {
        id: "pressure".into(),
        entry: entry.into(),
        nodes,
        routes,
        max_runtime_seconds: None,
        count_human_wait: false,
        on_runtime_limit: None,
        triggers: vec![],
        backlog: None,
    }
}
async fn until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
}
async fn running(t: &Live, node: &str) {
    let result=tokio::time::timeout(Duration::from_secs(15),async{
        loop{
            let state=t.handle.status();assert!(state.problem.is_none(),"{:?}",state.problem);
            if let Some(visit)=state.view.state.visits.values().find(|visit|visit.node==node)
                &&let Some(key)=&visit.operation
                &&t.journal.snapshot().await.unwrap().operations.get(key).is_some_and(|record|matches!(record.stage,OperationStage::Running)&&(!matches!(t.header.graph().node(node).unwrap(),Node::Agent{..})||record.current_input().is_some_and(|input|matches!(input.state,agentic_delivery_manager::adapters::inputs::InputState::Accepted{..})))){break;}
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }).await;
    assert!(
        result.is_ok(),
        "node {node}: phase {:?}, pause {:?}, uncertain {:?}",
        t.handle.status().view.state.phase,
        t.handle.status().view.state.pause_reason,
        t.handle.status().view.state.uncertain
    );
}
#[tokio::test]
async fn many_sequential_reusable_visits_reap_idle_pipes_and_reuse_one_logical_session() {
    const COUNT: usize = 16;
    let mut t = Live::with_options(
        |_, _| {
            let mut nodes = (0..COUNT)
                .map(|i| {
                    agent(
                        &format!("work-{i}"),
                        Context::Task,
                        SessionPolicy::ReuseTask,
                    )
                })
                .collect::<Vec<_>>();
            nodes.push(terminal());
            let routes = (0..COUNT)
                .map(|i| {
                    route(
                        &format!("work-{i}"),
                        "done",
                        if i + 1 == COUNT { "done" } else { "" },
                    )
                })
                .enumerate()
                .map(|(i, mut edge)| {
                    if i + 1 < COUNT {
                        edge.target = format!("work-{}", i + 1);
                    }
                    edge
                })
                .collect();
            let contexts = FakeContexts::default();
            contexts.bind(
                "work-0",
                vec![],
                Some(TaskId::new("explicit-task").unwrap()),
            );
            (base(nodes, routes, "work-0"), contexts)
        },
        Options {
            max_in_flight: 1,
            ..Options::default()
        },
        1024,
    )
    .await;
    t.completed().await;
    until(|| {
        t.port.stats().unwrap().active_operations == 0 && t.port.stats().unwrap().owned_jobs == 0
    })
    .await;
    let snapshot = t.journal.snapshot().await.unwrap();
    assert_eq!(snapshot.operations.len(), COUNT);
    let sessions = snapshot
        .operations
        .values()
        .map(|record| {
            assert!(matches!(record.stage, OperationStage::Completed { .. }));
            record.pi_session.as_ref().unwrap().plan.native_id.clone()
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(sessions.len(), 1);
    assert_eq!(t.port.stats().unwrap().known_sessions, 1);
    assert_eq!(t.scope.launches.lock().unwrap().len(), COUNT);
    assert_eq!(t.scope.live_children(), 0);
    assert_eq!(t.scope.max_live.load(Ordering::SeqCst), 1);
    t.close(true).await;
}
fn mixed(_: &Path, binary: &Path) -> (Workflow, FakeContexts) {
    let branches = (0..3)
        .map(|i| format!("agent-{i}"))
        .chain((0..3).map(|i| format!("command-{i}")))
        .chain(["ask".into()])
        .collect::<Vec<_>>();
    let mut nodes = vec![
        Node::Fork {
            id: "fork".into(),
            branches: branches.clone(),
            join: "join".into(),
        },
        Node::Join {
            id: "join".into(),
            fork: "fork".into(),
            next: "done".into(),
        },
        Node::Human {
            id: "ask".into(),
            question: "Explicit choice".into(),
            choices: [("go".into(), "Go".into())].into(),
            context: Context::Proposal,
        },
        terminal(),
    ];
    let mut routes = vec![route("ask", "go", "join")];
    for i in 0..3 {
        let name = format!("agent-{i}");
        nodes.push(agent(&name, Context::Proposal, SessionPolicy::Fresh));
        routes.push(route(&name, "done", "join"));
        let name = format!("command-{i}");
        nodes.push(Node::Command {
            id: name.clone(),
            argv: vec![
                binary.to_str().unwrap().into(),
                "--command".into(),
                "wait-exit".into(),
                format!("{name}-ready"),
                format!("{name}-release"),
            ],
            context: Context::Proposal,
        });
        for outcome in ["exited_zero", "exited_nonzero", "launch_error"] {
            routes.push(route(&name, outcome, "join"));
        }
    }
    (base(nodes, routes, "fork"), FakeContexts::default())
}
#[tokio::test]
async fn a_mixed_fork_queues_ready_branches_without_exceeding_two_actual_children() {
    let mut t = Live::with_hook(
        mixed,
        Options {
            max_in_flight: 2,
            ..Options::default()
        },
        1024,
        |scope| *scope.mode.lock().unwrap() = "driver-gated".into(),
    )
    .await;
    let mut completed = BTreeSet::new();
    while completed.len() < 6 {
        let node = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let status = t.handle.status();
                assert!(status.problem.is_none(), "{:?}", status.problem);
                if let Some(visit) = status.view.state.visits.values().find(|visit| {
                    visit.operation.is_some() && visit.started && !completed.contains(&visit.node)
                }) {
                    break visit.node.clone();
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
        running(&t, &node).await;
        assert!(t.port.stats().unwrap().active_operations <= 2);
        assert!(t.scope.live_children() <= 2);
        if node.starts_with("agent-") {
            std::fs::write(t.scope.root.join(format!("release-{node}")), b"finish").unwrap();
        } else {
            std::fs::write(t.cwd.join(format!("{node}-release")), b"finish").unwrap();
        }
        t.wait(|status| {
            !status
                .view
                .state
                .visits
                .values()
                .any(|visit| visit.node == node && visit.completion.is_none())
        })
        .await;
        completed.insert(node);
    }
    let gateway = HumanGateway::new(t.handle.clone());
    let answer = gateway.pending().questions[0].answer("go").unwrap();
    gateway.submit(Some(answer)).await.unwrap();
    drop(gateway);
    t.completed().await;
    assert_eq!(t.scope.launches.lock().unwrap().len(), 6);
    assert_eq!(t.scope.max_live.load(Ordering::SeqCst), 2);
    assert_eq!(t.scope.live_children(), 0);
    t.close(true).await;
}
#[tokio::test]
async fn a_noncontinuable_stopped_pi_pipe_cannot_consume_the_runtime_handlers_only_slot() {
    let mut t = Live::with_hook(
        |_, _| {
            let mut graph = base(
                vec![
                    agent("work", Context::Proposal, SessionPolicy::Fresh),
                    agent("handler", Context::Proposal, SessionPolicy::Fresh),
                    terminal(),
                ],
                vec![
                    route("work", "done", "done"),
                    route("handler", "done", "done"),
                ],
                "work",
            );
            graph.max_runtime_seconds = Some(1);
            graph.on_runtime_limit = Some("handler".into());
            (graph, FakeContexts::default())
        },
        Options {
            max_in_flight: 1,
            ..Options::default()
        },
        1024,
        |scope| *scope.mode.lock().unwrap() = "driver-gated".into(),
    )
    .await;
    running(&t, "work").await;
    t.clock.advance(Duration::from_secs(1)).unwrap();
    t.handle.control(Control::Tick).await.unwrap();
    running(&t, "handler").await;
    let snapshot = t.journal.snapshot().await.unwrap();
    assert!(snapshot.operations.values().any(|record| matches!(
        record.stage,
        OperationStage::Quiescent { continuable: false }
    )));
    assert_eq!(t.scope.max_live.load(Ordering::SeqCst), 1);
    std::fs::write(t.scope.root.join("release-handler"), b"finish handler").unwrap();
    t.completed().await;
    assert_eq!(t.scope.launches.lock().unwrap().len(), 2);
    assert_eq!(t.scope.live_children(), 0);
    t.close(true).await;
}
#[tokio::test]
async fn refused_history_reuse_does_not_erase_a_completed_receipt_from_the_native_owner_cache() {
    let mut t = Live::with_hook(
        |_, _| {
            (
                base(
                    vec![
                        agent("work", Context::Proposal, SessionPolicy::Fresh),
                        terminal(),
                    ],
                    vec![route("work", "done", "done")],
                    "work",
                ),
                FakeContexts::default(),
            )
        },
        Options::default(),
        1024,
        |scope| *scope.mode.lock().unwrap() = "driver-no-history".into(),
    )
    .await;
    t.completed().await;
    let snapshot = t.journal.snapshot().await.unwrap();
    let record = snapshot.operations.values().next().unwrap();
    assert!(matches!(record.stage, OperationStage::Completed { .. }));
    assert!(
        record.pi_session.as_ref().unwrap().checkpoint.is_none(),
        "missing retained input must never become a reusable history proof"
    );
    t.close(true).await;
}
#[tokio::test]
async fn an_interrupted_command_releases_live_capacity_without_evicting_its_durable_evidence() {
    let mut t = Live::with_options(
        |_, binary| {
            let command = |id: &str, args: Vec<String>| Node::Command {
                id: id.into(),
                argv: std::iter::once(binary.to_str().unwrap().to_owned())
                    .chain(["--command".into()])
                    .chain(args)
                    .collect(),
                context: Context::Proposal,
            };
            let mut graph = base(
                vec![
                    command("work", vec!["hold".into(), "command-ready".into()]),
                    command("handler", vec!["exit".into(), "0".into()]),
                    terminal(),
                ],
                vec![],
                "work",
            );
            for node in ["work", "handler"] {
                for outcome in ["exited_zero", "exited_nonzero", "launch_error"] {
                    graph.routes.push(route(node, outcome, "done"));
                }
            }
            graph.max_runtime_seconds = Some(1);
            graph.on_runtime_limit = Some("handler".into());
            (graph, FakeContexts::default())
        },
        Options {
            max_in_flight: 1,
            ..Options::default()
        },
        1024,
    )
    .await;
    running(&t, "work").await;
    t.wait(|status| status.view.state.visits.values().any(|visit| visit.started))
        .await;
    t.clock.advance(Duration::from_secs(1)).unwrap();
    t.handle.control(Control::Tick).await.unwrap();
    t.completed().await;
    let snapshot = t.journal.snapshot().await.unwrap();
    assert_eq!(snapshot.operations.len(), 2);
    assert!(snapshot.operations.values().any(|record| matches!(
        record.stage,
        OperationStage::Quiescent { continuable: false }
    )));
    assert!(snapshot.operations.values().any(|record| matches!(
        record.stage,
        OperationStage::Completed {
            completion: Completion::Command { exit: Some(0) },
            ..
        }
    )));
    assert_eq!(t.scope.launches.lock().unwrap().len(), 2);
    assert_eq!(t.scope.max_live.load(Ordering::SeqCst), 1);
    assert_eq!(t.scope.live_children(), 0);
    t.close(true).await;
}
#[tokio::test]
async fn host_cleanup_stops_original_scopes_when_a_new_writer_has_fenced_old_controller_controls() {
    let mut t = Live::with_hook(
        |cwd, binary| {
            let mut graph = mixed(cwd, binary).0;
            if let Node::Fork { branches, .. } = &mut graph.nodes[0] {
                branches.retain(|name| name == "agent-0" || name == "command-0");
            }
            graph.nodes.retain(|node| {
                matches!(
                    node.id(),
                    "fork" | "join" | "done" | "agent-0" | "command-0"
                )
            });
            graph
                .routes
                .retain(|edge| matches!(edge.source.as_str(), "agent-0" | "command-0"));
            (graph, FakeContexts::default())
        },
        Options {
            max_in_flight: 2,
            ..Options::default()
        },
        1024,
        |scope| *scope.mode.lock().unwrap() = "driver-gated".into(),
    )
    .await;
    running(&t, "agent-0").await;
    running(&t, "command-0").await;
    t.wait(|status| {
        status
            .view
            .state
            .visits
            .values()
            .filter(|visit| visit.started)
            .count()
            == 2
    })
    .await;
    t.task.take().unwrap().abort();
    t.closed.clone().wait().await.unwrap();
    let store = RunStore::open(t.root.path(), &t.header.run, "project", "environment")
        .await
        .unwrap();
    assert_eq!(t.journal.snapshot().await.unwrap().operations.len(), 2);
    assert_eq!(t.journal.controller_epoch(), 2);
    let report = t.owner.take().unwrap().close().await.unwrap();
    assert_eq!(report.uncertain.len(), 2);
    let pi = t.pi.close().await.unwrap();
    let command = t.command.close().await.unwrap();
    assert_eq!(pi.len(), 1);
    assert_eq!(command.len(), 1);
    assert_eq!(
        t.pi.close().await.unwrap(),
        pi,
        "removing a pipe cannot erase unresolved scope evidence"
    );
    assert_eq!(t.command.close().await.unwrap(), command);
    assert_eq!(t.scope.live_children(), 0);
    assert!(t.scope.stops.load(Ordering::SeqCst) >= 2);
    assert_eq!(t.scope.launches.lock().unwrap().len(), 2);
    assert!(
        t.journal
            .snapshot()
            .await
            .unwrap()
            .operations
            .values()
            .all(|record| !matches!(record.stage, OperationStage::Completed { .. }))
    );
    store.close().await.unwrap();
    drop(t.handle);
    drop(t.port);
    drop(t.prepared);
    drop(t.pi);
    drop(t.command);
    Arc::try_unwrap(t.journal)
        .ok()
        .expect("native owner leaked after explicit host close")
        .close()
        .await
        .unwrap();
}
