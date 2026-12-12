use agentic_delivery_manager::{
    decisions::{
        CommandResult, Decision, ExecutionContext, TraversalCounts, command_outcome, join_decision,
        resolve_outcome,
    },
    evaluation::evaluate,
    model::{Agent, Context, Limits, TerminalResult, Workflow},
    validation::validate_workflow,
};
use std::collections::BTreeMap;
fn graph() -> Workflow {
    let code = r#"
from adm import workflow, agent, human, terminal, route
workflow('delivery','implement',[
 agent('implement','a',['ready'],context='task'),
 agent('review','a',['approved','needs_changes','blocked'],context='task'),
 human('ask','Next?',{'retry':'Retry','stop':'Stop'},context='task'),
 terminal('done','Done','succeeded'),terminal('blocked','Blocked','blocked'),
],[route('implement','ready','review'),route('review','approved','done'),
 route('review','needs_changes','implement',max_traversals=3),route('review','blocked','ask'),
 route('ask','retry','implement'),route('ask','stop','blocked')])
"#;
    let graph = evaluate("decisions.py", code, &BTreeMap::new(), &Limits::default()).unwrap();
    let agents = BTreeMap::from([(
        "a".into(),
        Agent {
            id: "a".into(),
            harness: "pi".into(),
            instructions: "x".into(),
            skills: vec![],
            source: "a.yaml".into(),
        },
    )]);
    validate_workflow(graph, "decisions.py", &agents, &Limits::default()).unwrap()
}
#[test]
fn supplied_outcomes_pending_input_and_terminals() {
    let g = graph();
    assert_eq!(
        resolve_outcome(&g, "review", Some("approved")).unwrap(),
        Decision::Next("done".into())
    );
    assert_eq!(resolve_outcome(&g, "ask", None).unwrap(), Decision::Pending);
    assert!(resolve_outcome(&g, "review", None).is_err());
    assert!(resolve_outcome(&g, "review", Some("looks_good")).is_err());
    assert!(resolve_outcome(&g, "ask", Some("invented")).is_err());
    assert_eq!(
        resolve_outcome(&g, "blocked", None).unwrap(),
        Decision::Complete(TerminalResult::Blocked)
    );
    assert_eq!(
        resolve_outcome(&g, "done", None).unwrap(),
        Decision::Complete(TerminalResult::Succeeded)
    );
}
#[test]
fn process_outcomes_are_only_mechanical_facts() {
    assert_eq!(command_outcome(CommandResult::Exited(0)), "exited_zero");
    assert_eq!(command_outcome(CommandResult::Exited(8)), "exited_nonzero");
    assert_eq!(command_outcome(CommandResult::LaunchError), "launch_error");
}
#[test]
fn route_counts_are_not_node_visits_and_scopes_do_not_leak() {
    let g = graph();
    let mut counts = TraversalCounts::default();
    let a = ExecutionContext {
        run: "run1",
        proposal: "p",
        task: Some("a"),
    };
    for _ in 0..20 {
        assert_eq!(
            counts.take(&g, "implement", Some("ready"), &a).unwrap(),
            Decision::Next("review".into())
        );
    }
    for _ in 0..3 {
        assert_eq!(
            counts
                .take(&g, "review", Some("needs_changes"), &a)
                .unwrap(),
            Decision::Next("implement".into())
        );
    }
    assert!(matches!(
        counts
            .take(&g, "review", Some("needs_changes"), &a)
            .unwrap(),
        Decision::Paused(_)
    ));
    let b = ExecutionContext {
        task: Some("b"),
        ..a.clone()
    };
    assert_eq!(
        counts
            .take(&g, "review", Some("needs_changes"), &b)
            .unwrap(),
        Decision::Next("implement".into())
    );
    let next_run = ExecutionContext {
        run: "run2",
        ..a.clone()
    };
    assert_eq!(
        counts
            .take(&g, "review", Some("needs_changes"), &next_run)
            .unwrap(),
        Decision::Next("implement".into())
    );
    assert_eq!(counts.take(&g, "ask", None, &a).unwrap(), Decision::Pending);
}
#[test]
fn proposal_caps_share_allowance_and_handlers_do_not_reset_it() {
    let mut g = graph();
    g.routes[2].limit_scope = Some(Context::Proposal);
    g.routes[2].on_limit = Some("ask".into());
    let mut counts = TraversalCounts::default();
    for id in ["a", "b", "c"] {
        let ctx = ExecutionContext {
            run: "r",
            proposal: "p",
            task: Some(id),
        };
        assert_eq!(
            counts
                .take(&g, "review", Some("needs_changes"), &ctx)
                .unwrap(),
            Decision::Next("implement".into())
        );
    }
    let ctx = ExecutionContext {
        run: "r",
        proposal: "p",
        task: Some("d"),
    };
    for _ in 0..2 {
        assert_eq!(
            counts
                .take(&g, "review", Some("needs_changes"), &ctx)
                .unwrap(),
            Decision::Next("ask".into())
        );
    }
}
#[test]
fn task_caps_require_a_task_identity() {
    let g = graph();
    let mut counts = TraversalCounts::default();
    assert!(
        counts
            .take(
                &g,
                "review",
                Some("needs_changes"),
                &ExecutionContext {
                    run: "r",
                    proposal: "p",
                    task: None
                }
            )
            .is_err()
    );
}
#[test]
fn joins_require_all_current_round_receipts_without_erasing_old_facts() {
    let code = r#"
from adm import workflow, fork, join, human, terminal, route
workflow('parallel','fork',[
 fork('fork',['x','y'],'joined'),human('x','X?',{'yes':'Yes'}),human('y','Y?',{'no':'No'}),
 join('joined','fork','done'),terminal('done','Done','succeeded'),
],[route('x','yes','joined'),route('y','no','joined')])
"#;
    let g = evaluate("join.py", code, &BTreeMap::new(), &Limits::default()).unwrap();
    let mut receipts = BTreeMap::from([("x".into(), "round1".into())]);
    assert_eq!(
        join_decision(&g, "joined", "round1", &receipts).unwrap(),
        Decision::Pending
    );
    assert_eq!(receipts.len(), 1);
    receipts.insert("y".into(), "round1".into());
    assert_eq!(
        join_decision(&g, "joined", "round1", &receipts).unwrap(),
        Decision::Next("done".into())
    );
    assert_eq!(
        join_decision(&g, "joined", "round2", &receipts).unwrap(),
        Decision::Pending
    );
    receipts.insert("x".into(), "round2".into());
    assert_eq!(
        join_decision(&g, "joined", "round2", &receipts).unwrap(),
        Decision::Pending
    );
    receipts.insert("unexpected".into(), "round2".into());
    assert!(join_decision(&g, "joined", "round2", &receipts).is_err());
}
