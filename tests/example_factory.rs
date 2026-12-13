use agentic_delivery_manager::{load_factory, model::Node};
use serde_json::json;
use std::{collections::BTreeMap, path::Path};
#[test]
fn checked_example_has_the_prescribed_task_loop_parallelism_and_availability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/proposal-factory");
    let factory = load_factory(&root).unwrap();
    let graph = &factory.workflows["proposal-delivery"].graph;
    let nodes: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|n| {
            (
                n.id(),
                match n {
                    Node::Issue { .. } => "issue",
                    Node::Agent { .. } => "agent",
                    Node::Command { .. } => "command",
                    Node::Human { .. } => "human",
                    Node::Terminal { .. } => "terminal",
                    Node::Fork { .. } => "fork",
                    Node::Join { .. } => "join",
                },
            )
        })
        .collect();
    let routes: BTreeMap<_, _> = graph
        .routes
        .iter()
        .map(|r| (format!("{}.{}", r.source, r.outcome), r.target.as_str()))
        .collect();
    let availability: BTreeMap<_, _> = factory
        .agents
        .iter()
        .map(|(id, a)| (id, &a.skills))
        .collect();
    let sessions: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .filter_map(|n| {
            if let Node::Agent { id, session, .. } = n {
                Some((id, session))
            } else {
                None
            }
        })
        .collect();
    let rework = graph
        .routes
        .iter()
        .find(|r| r.source == "assess" && r.outcome == "rework")
        .unwrap();
    let actual = json!({"workflow":graph.id,"entry":graph.entry,"nodes":nodes,"routes":routes,"agent_skills":availability,"sessions":sessions,
  "rework":{"max_traversals":rework.max_traversals,"scope":rework.limit_scope,"on_limit":rework.on_limit},
  "runtime":{"seconds":graph.max_runtime_seconds,"count_human_wait":graph.count_human_wait},
  "selected_skills":factory.skills.keys().collect::<Vec<_>>()});
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../examples/proposal-factory/expected.json")).unwrap();
    assert_eq!(actual, expected);
    assert!(matches!(graph.node("test"),Some(Node::Command{argv,..}) if argv==&["cargo","test"]));
    assert!(
        factory.skills["code-review"]
            .files
            .contains_key("scripts/reminder.sh")
    );
}
