use agentic_delivery_manager::{
    evaluation::evaluate,
    model::{Agent, Context, Limits, Node, SessionPolicy, Workflow},
    validation::validate_workflow,
};
use std::collections::BTreeMap;

fn agents() -> BTreeMap<String, Agent> {
    ["dev", "reviewer"]
        .into_iter()
        .map(|id| {
            (
                id.into(),
                Agent {
                    id: id.into(),
                    harness: "pi".into(),
                    instructions: "Work".into(),
                    skills: vec![],
                    source: format!("{id}.yaml"),
                },
            )
        })
        .collect()
}
fn parse(code: &str) -> Workflow {
    evaluate("flow.py", code, &BTreeMap::new(), &Limits::default()).unwrap()
}
fn validate(graph: Workflow) -> Result<Workflow, String> {
    validate_workflow(graph, "flow.py", &agents(), &Limits::default()).map_err(|e| e.to_string())
}
fn sequential() -> Workflow {
    parse(
        r#"
from adm import workflow, agent, route, terminal
workflow('delivery', 'implement', [
 agent('implement', 'dev', ['ready'], context='task'),
 agent('review', 'reviewer', ['approved', 'needs_changes'], context='task'),
 terminal('done', 'Accepted', 'succeeded'),
], [route('implement','ready','review'), route('review','approved','done'),
    route('review','needs_changes','implement')])
"#,
    )
}
fn parallel() -> Workflow {
    parse(
        r#"
from adm import workflow, agent, command, route, terminal, fork, join
workflow('parallel', 'implement', [
 agent('implement','dev',['ready'],context='task'),
 fork('checks',['test','review'],'checked'),
 command('test',['cargo','test'],context='task'),
 agent('review','reviewer',['approved','needs_changes'],context='task'),
 join('checked','checks','assess'),
 agent('assess','reviewer',['accepted','rework'],context='task'),
 terminal('done','Accepted','succeeded'),
], [route('implement','ready','checks'),
 route('test','exited_zero','checked'),route('test','exited_nonzero','checked'),route('test','launch_error','checked'),
 route('review','approved','checked'),route('review','needs_changes','checked'),
 route('assess','accepted','done'),route('assess','rework','implement',max_traversals=3)])
"#,
    )
}
#[test]
fn loops_caps_defaults_and_terminal_only_graphs() {
    let g = validate(sequential()).unwrap();
    assert!(matches!(
        g.nodes[0],
        Node::Agent {
            session: SessionPolicy::Fresh,
            ..
        }
    ));
    assert!(!g.count_human_wait);
    let mut reuse = sequential();
    if let Node::Agent { session, .. } = &mut reuse.nodes[0] {
        *session = SessionPolicy::ReuseTask;
    }
    assert!(validate(reuse).is_ok());
    let g = validate(parallel()).unwrap();
    assert_eq!(g.routes.last().unwrap().limit_scope, Some(Context::Task));
    let g = parse(
        "from adm import workflow, terminal\nworkflow('empty','done',[terminal('done','No work','succeeded')],[])",
    );
    assert!(validate(g).is_ok());
}
#[test]
fn graph_integrity_and_node_contract_errors() {
    let mut cases = vec![];
    let mut g = sequential();
    g.nodes.push(g.nodes[0].clone());
    cases.push((g, "duplicate node"));
    let mut g = sequential();
    g.entry = "missing".into();
    cases.push((g, "unknown entry"));
    let mut g = sequential();
    g.routes[0].target = "missing".into();
    cases.push((g, "unknown target"));
    let mut g = sequential();
    if let Node::Agent { agent, .. } = &mut g.nodes[0] {
        *agent = "absent".into();
    }
    cases.push((g, "unknown agent"));
    let mut g = sequential();
    g.routes.pop();
    cases.push((g, "missing route"));
    let mut g = sequential();
    g.routes[0].outcome = "unknown".into();
    cases.push((g, "undeclared"));
    let mut g = sequential();
    g.routes.push(g.routes[0].clone());
    cases.push((g, "duplicate route"));
    let mut g = sequential();
    if let Node::Agent { outcomes, .. } = &mut g.nodes[0] {
        outcomes.push("ready".into());
    }
    cases.push((g, "unique"));
    let mut g = sequential();
    if let Node::Agent {
        session, context, ..
    } = &mut g.nodes[0]
    {
        *session = SessionPolicy::ReuseTask;
        *context = Context::Proposal;
    }
    cases.push((g, "task context"));
    let mut g = sequential();
    g.nodes.push(Node::Terminal {
        id: "unused".into(),
        label: "unused".into(),
        result: agentic_delivery_manager::model::TerminalResult::Blocked,
    });
    cases.push((g, "unreachable"));
    let mut g = sequential();
    g.routes[1].target = "implement".into();
    cases.push((g, "no path"));
    let mut g = parallel();
    if let Node::Command { argv, .. } = &mut g.nodes[2] {
        argv.clear();
    }
    cases.push((g, "executable"));
    let mut g = parallel();
    if let Node::Terminal { label, .. } = g.nodes.last_mut().unwrap() {
        label.clear();
    }
    cases.push((g, "empty"));
    for (g, expected) in cases {
        let e = validate(g).unwrap_err();
        assert!(e.contains(expected), "expected {expected}: {e}");
        assert!(e.contains("flow.py"));
    }
}
#[test]
fn parallel_structure_rejects_escapes_crossings_and_bad_pairs() {
    let mut cases = vec![];
    let mut g = parallel();
    if let Node::Fork { join, .. } = &mut g.nodes[1] {
        *join = "done".into();
    }
    cases.push((g, "matching join"));
    let mut g = parallel();
    if let Node::Join { fork, .. } = &mut g.nodes[4] {
        *fork = "implement".into();
    }
    cases.push((g, "owning fork"));
    let mut g = parallel();
    if let Node::Fork { branches, .. } = &mut g.nodes[1] {
        branches.truncate(1);
    }
    cases.push((g, "two distinct"));
    let mut g = parallel();
    g.routes[1].target = "review".into();
    cases.push((g, "overlap"));
    let mut g = parallel();
    g.routes[2].target = "done".into();
    cases.push((g, "terminal before joining"));
    let mut g = parallel();
    g.routes[5].target = "implement".into();
    cases.push((g, "before joining"));
    let mut g = parallel();
    g.routes[1].max_traversals = Some(2);
    g.routes[1].on_limit = Some("done".into());
    cases.push((g, "terminal before joining"));
    for (g, expected) in cases {
        let e = validate(g).unwrap_err();
        assert!(e.contains(expected), "expected {expected}: {e}");
    }
}
#[test]
fn nested_parallel_sections_and_internal_loops_are_valid() {
    let code = r#"
from adm import workflow, agent, fork, join, terminal, route
workflow('nested','outer',[
 fork('outer',['inner','other'],'outer_join'),
 fork('inner',['x','y'],'inner_join'),
 agent('x','dev',['again','done']),agent('y','dev',['done']),agent('other','dev',['done']),
 join('inner_join','inner','after_inner'),agent('after_inner','dev',['done']),
 join('outer_join','outer','done'),terminal('done','Done','succeeded'),
],[route('x','again','x'),route('x','done','inner_join'),route('y','done','inner_join'),
 route('other','done','outer_join'),route('after_inner','done','outer_join')])
"#;
    assert!(validate(parse(code)).is_ok());
}
#[test]
fn workflow_entry_cannot_bypass_a_parallel_fork() {
    // Every node is reachable from each entry through the continuation's rework
    // loop, so reachability alone cannot detect the missing initial fork round.
    for entry in ["test", "review", "checked"] {
        let mut graph = parallel();
        graph.entry = entry.into();
        let error = validate(graph).unwrap_err();
        assert!(
            error.contains("workflow.parallel.entry"),
            "{entry}: {error}"
        );
        assert!(error.contains("parallel"), "{entry}: {error}");
    }
    let mut graph = parallel();
    graph.entry = "checks".into();
    assert!(validate(graph).is_ok());
}

#[test]
fn runtime_handler_cannot_bypass_a_parallel_fork() {
    for handler in ["test", "review", "checked"] {
        let mut graph = parallel();
        graph.max_runtime_seconds = Some(60);
        graph.on_runtime_limit = Some(handler.into());
        let error = validate(graph).unwrap_err();
        assert!(
            error.contains("workflow.parallel.on_runtime_limit"),
            "{handler}: {error}"
        );
    }
    for handler in ["done", "implement", "checks"] {
        let mut graph = parallel();
        graph.max_runtime_seconds = Some(60);
        graph.on_runtime_limit = Some(handler.into());
        assert!(validate(graph).is_ok(), "{handler}");
    }
}

#[test]
fn nested_fork_entry_requires_its_outer_fork() {
    let graph = parse(
        r#"
from adm import workflow, agent, fork, join, terminal, route
workflow('nested','outer',[
 fork('outer',['inner','other'],'outer_join'),
 fork('inner',['x','y'],'inner_join'),
 agent('x','dev',['done']),agent('y','dev',['done']),agent('other','dev',['done']),
 join('inner_join','inner','outer_join'),
 join('outer_join','outer','assess'),agent('assess','dev',['again','done']),
 terminal('done','Done','succeeded'),
],[route('x','done','inner_join'),route('y','done','inner_join'),
 route('other','done','outer_join'),route('assess','again','outer'),route('assess','done','done')])
"#,
    );
    assert!(validate(graph.clone()).is_ok());
    for entry in ["inner", "x", "inner_join", "outer_join"] {
        let mut bad = graph.clone();
        bad.entry = entry.into();
        let error = validate(bad).unwrap_err();
        assert!(error.contains("workflow.nested.entry"), "{entry}: {error}");
    }
}

#[test]
fn limits_are_optional_scoped_positive_and_have_valid_handlers() {
    let mut g = sequential();
    g.routes[2].max_traversals = Some(3);
    g.routes[2].limit_scope = Some(Context::Proposal);
    let g = validate(g).unwrap();
    assert_eq!(g.routes[2].limit_scope, Some(Context::Proposal));
    let mut bad = g.clone();
    bad.routes[2].max_traversals = Some(0);
    assert!(validate(bad).unwrap_err().contains("positive"));
    let mut bad = g.clone();
    bad.routes[2].on_limit = Some("missing".into());
    assert!(validate(bad).unwrap_err().contains("handler"));
    let mut bad = g.clone();
    bad.max_runtime_seconds = Some(0);
    assert!(validate(bad).is_err());
    let mut handled = g.clone();
    handled.routes[2].on_limit = Some("done".into());
    assert!(validate(handled).is_ok());
    let mut good = g;
    good.max_runtime_seconds = Some(60);
    good.on_runtime_limit = Some("done".into());
    good.count_human_wait = true;
    assert!(validate(good).unwrap().count_human_wait);
}
#[test]
fn strict_wire_types_reject_extra_fields_invalid_kinds_and_limits() {
    for fragment in [
        "n = command('x',['true']); n['retry'] = 3",
        "n = terminal('x','x','succeeded'); n['routes'] = []",
        "n = {'kind':'custom-plugin', 'id':'x'}",
    ] {
        let code = format!(
            "from adm import workflow, command, terminal\n{fragment}\nworkflow('bad','x',[n],[])"
        );
        assert!(evaluate("bad.py", &code, &BTreeMap::new(), &Limits::default()).is_err());
    }
    let code = "from adm import workflow, terminal, route\nworkflow('bad','x',[terminal('x','x','succeeded')],[route('x','a','x',max_traversals=-1)])";
    assert!(evaluate("bad.py", code, &BTreeMap::new(), &Limits::default()).is_err());
}
#[test]
fn human_choices_are_not_fixed_approval_vocabulary() {
    let code = "from adm import workflow, human, terminal, route\nworkflow('input','ask',[human('ask','Next?',{'retry':'Retry','debug':'Debug','stop':'Stop'}),terminal('done','Done','blocked')],[route('ask','retry','done'),route('ask','debug','done'),route('ask','stop','done')])";
    assert!(validate(parse(code)).is_ok());
}
#[test]
fn commands_can_route_every_exit_to_explicit_verification() {
    let code = "from adm import workflow, agent, command, human, terminal, route\nworkflow('verify','test',[command('test',['cargo','test']),agent('verify','reviewer',['ok']),human('help','Launch failed',{'stop':'Stop'}),terminal('done','Done','succeeded')],[route('test','exited_zero','verify'),route('test','exited_nonzero','verify'),route('test','launch_error','help'),route('verify','ok','done'),route('help','stop','done')])";
    assert!(validate(parse(code)).is_ok());
}

#[test]
fn graph_size_limits_are_enforced() {
    let limits = Limits {
        nodes: 1,
        ..Limits::default()
    };
    assert!(validate_workflow(sequential(), "flow.py", &agents(), &limits).is_err());
}
