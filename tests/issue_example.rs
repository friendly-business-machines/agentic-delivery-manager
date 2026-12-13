use agentic_delivery_manager::{
    issues::{ContextTarget, IssueTarget, Operation},
    load_factory,
    model::{Context, Node, ResolvedFactory},
};
use std::path::Path;
#[test]
fn version_two_example_is_a_complete_offline_first_class_graph_with_explicit_routes() {
    let factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    assert_eq!(factory.schema_version, 2);
    assert_eq!(factory.agents.len(), 0);
    let graph = &factory.workflows["explicit-issue-review"].graph;
    assert_eq!(graph.nodes.len(), 5);
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| matches!(n, Node::Command { .. } | Node::Agent { .. }))
    );
    assert!(matches!(
        graph.node("inspect_candidates"),
        Some(Node::Issue {
            operation: Operation::List,
            target: None,
            ..
        })
    ));
    assert!(matches!(
        graph.node("record_finding"),
        Some(Node::Issue {
            operation: Operation::CommentAdd,
            target: Some(IssueTarget::Context(ContextTarget {
                context: Context::Proposal
            })),
            ..
        })
    ));
    for id in ["inspect_candidates", "record_finding"] {
        for outcome in graph.node(id).unwrap().outcomes() {
            assert_eq!(
                graph
                    .routes
                    .iter()
                    .filter(|r| r.source == id && r.outcome == outcome)
                    .count(),
                1
            );
        }
    }
    assert!(!graph.nodes.iter().any(|n| matches!(
        n,
        Node::Issue {
            operation: Operation::Transition,
            ..
        }
    )));
    let restored: ResolvedFactory =
        serde_json::from_slice(&factory.canonical_bytes().unwrap()).unwrap();
    assert_eq!(factory, restored);
    assert_eq!(
        load_factory(Path::new("examples/proposal-factory"))
            .unwrap()
            .schema_version,
        1
    );
    assert!(factory.declaration_api.contains("def issue("));
}
