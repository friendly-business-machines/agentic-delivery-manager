#[path = "support/beads.rs"]
mod beads;
use agentic_delivery_manager::{
    issues::{process::fake::*, *},
    runner::issue_execution::IssueCallOutcome,
};
pub use beads::*;
fn native_comment(id: &str, body: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"issue_id":"bd-one","author":"Native User","text":body,"created_at":"2026-12-01T10:00:00Z"})
}
fn edge(other: &str, kind: &str) -> serde_json::Value {
    serde_json::json!({"issue_id":"bd-one","depends_on_id":other,"type":kind,"created_at":"2026-12-01T10:00:00Z"})
}
fn get(f: &Fixture, id: &str) {
    f.scope
        .push(Script::output(envelope(serde_json::json!([issue(id)]))));
}
#[tokio::test]
async fn beads_native_comments_preserve_ids_markdown_and_pagination_without_notes_substitution() {
    let f = Fixture::new();
    f.version();
    get(&f, "bd-one");
    let body = "--claim-next; $(not shell)\n---\n**Review finding.**";
    f.scope.push(Script::output(envelope(native_comment(
        "native-comment-id",
        body,
    ))));
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: f.reference("bd-one"),
            body: body.into(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Comment(comment) = response.data else {
        panic!()
    };
    assert_eq!(comment.id.as_deref(), Some("native-comment-id"));
    assert_eq!(comment.body, body);
    assert_eq!(comment.author.unwrap().name, "Native User");
    let calls = f.scope.calls();
    assert_eq!(
        calls[2].args,
        vec!["comments", "add", "bd-one", "--json", "--", body]
    );
    assert!(
        !calls[2]
            .args
            .iter()
            .any(|a| a.starts_with("--description=") || a.starts_with("--notes="))
    );
    f.version();
    get(&f, "bd-one");
    f.scope.push(Script::output(envelope(serde_json::json!([
        native_comment("one", "First"),
        native_comment("two", "Second")
    ]))));
    let ResultData::Comments(page) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference("bd-one"),
            page: PageRequest {
                size: 1,
                continuation: None,
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    assert_eq!(page.items[0].id.as_deref(), Some("one"));
    f.version();
    get(&f, "bd-one");
    f.scope.push(Script::output(envelope(serde_json::json!([
        native_comment("one", "First"),
        native_comment("two", "Second")
    ]))));
    let ResultData::Comments(page) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference("bd-one"),
            page: PageRequest {
                size: 1,
                continuation: page.continuation,
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(page.items[0].id.as_deref(), Some("two"));
    assert_eq!(page.completeness, Completeness::Complete);
}
#[tokio::test]
async fn beads_relationship_reads_request_raw_edges_without_dropping_native_dependencies_in_neighbor_projection()
 {
    let f = Fixture::new();
    f.version();
    get(&f, "bd-one");
    f.scope.push(Script::output(envelope(serde_json::json!([
        edge("bd-prerequisite", "blocks"),
        edge("bd-parent", "parent-child"),
        edge("bd-related", "related")
    ]))));
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference("bd-one"),
            page: PageRequest::default(),
        })
        .await,
    );
    let ResultData::Relationships(page) = response.data else {
        panic!()
    };
    assert_eq!(page.items.len(), 3);
    assert_eq!(page.items[0].kind, RelationshipKind::BlockedBy);
    assert_eq!(page.items[0].issue, f.reference("bd-one"));
    assert_eq!(page.items[0].other, f.reference("bd-prerequisite"));
    assert_eq!(page.items[1].kind, RelationshipKind::ChildOf);
    assert_eq!(page.items[2].kind, RelationshipKind::Related);
    let calls = f.scope.calls();
    assert_eq!(
        calls[2].args,
        vec![
            "dep",
            "list",
            "bd-one",
            "bd-one",
            "--direction=down",
            "--json",
            "--readonly"
        ]
    );
}
#[tokio::test]
async fn beads_dependency_mutations_preserve_blocking_direction_parent_and_related_native_types() {
    for (kind, native) in [
        (RelationshipKind::BlockedBy, "blocks"),
        (RelationshipKind::ChildOf, "parent-child"),
        (RelationshipKind::Related, "related"),
    ] {
        let f = Fixture::new();
        f.version();
        get(&f, "bd-one");
        get(&f, "bd-two");
        f.scope
            .push(Script::output(envelope(serde_json::json!([]))));
        f.scope.push(Script::output(envelope(serde_json::json!({"issue_id":"bd-one","depends_on_id":"bd-two","type":native,"status":"added"}))));
        let response = result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference("bd-one"),
                kind,
                other: f.reference("bd-two"),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        let ResultData::Relationship(relation) = response.data else {
            panic!()
        };
        assert_eq!(relation.kind, kind);
        assert_eq!(relation.issue, f.reference("bd-one"));
        assert_eq!(relation.other, f.reference("bd-two"));
        assert_eq!(
            f.scope.calls()[4].args,
            vec![
                "dep",
                "add",
                "bd-one",
                "bd-two",
                &format!("--type={native}"),
                "--json"
            ]
        );
        f.version();
        get(&f, "bd-one");
        f.scope
            .push(Script::output(envelope(serde_json::json!([edge(
                "bd-two", native
            )]))));
        f.scope.push(Script::output(envelope(serde_json::json!({"issue_id":"bd-one","depends_on_id":"bd-two","status":"removed","removed":true}))));
        let response = result(
            f.call(IssueAction::RelationRemove {
                issue: f.reference("bd-one"),
                relation_id: relation.id,
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        assert!(matches!(response.data, ResultData::Acknowledgement { .. }));
        assert_eq!(
            f.scope.calls()[8].args,
            vec!["dep", "remove", "bd-one", "bd-two", "--json"]
        );
    }
}
#[tokio::test]
async fn unrepresentable_external_native_edge_kinds_or_partial_batch_warnings_are_not_fabricated_empty_relations()
 {
    for mode in 0..3 {
        let f = Fixture::new();
        f.version();
        get(&f, "bd-one");
        let mut script = Script::output(envelope(serde_json::json!([edge(
            if mode == 1 {
                "external:other"
            } else {
                "bd-two"
            },
            if mode == 0 { "tracks" } else { "blocks" }
        )])));
        if mode == 2 {
            script.stdout = vec![PipeEvent::Bytes(
                envelope(serde_json::json!([])).into_bytes(),
            )];
            script.stderr = vec![PipeEvent::Bytes(b"warning: missing native anchor".to_vec())];
        }
        f.scope.push(script);
        let response = result(
            f.call(IssueAction::RelationsList {
                issue: f.reference("bd-one"),
                page: PageRequest::default(),
            })
            .await,
        );
        assert_ne!(response.outcome, Outcome::Succeeded);
        assert_ne!(response.outcome, Outcome::Empty);
        assert!(matches!(response.data, ResultData::None));
    }
}
#[tokio::test]
async fn beads_native_type_conflicts_and_foreign_edge_tokens_are_rejected_without_mutation() {
    let f = Fixture::new();
    f.version();
    get(&f, "bd-one");
    get(&f, "bd-two");
    f.scope
        .push(Script::output(envelope(serde_json::json!([edge(
            "bd-two", "related"
        )]))));
    let response = result(
        f.call(IssueAction::RelationAdd {
            issue: f.reference("bd-one"),
            kind: RelationshipKind::BlockedBy,
            other: f.reference("bd-two"),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Conflict);
    assert_eq!(f.scope.calls().len(), 4);
    f.version();
    let token=serde_json::json!({"version":1,"connection_fingerprint":"foreign","issue_id":"bd-one","depends_on_id":"bd-two","native_id":null}).to_string();
    let response = result(
        f.call(IssueAction::RelationRemove {
            issue: f.reference("bd-one"),
            relation_id: token,
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert_eq!(f.scope.calls().len(), 5);
}
#[tokio::test]
async fn lost_native_comment_and_relationship_replies_never_trigger_replay_claims_ready_or_repository_git_actions()
 {
    let f = Fixture::new();
    f.version();
    get(&f, "bd-one");
    f.scope.push(Script::output("lost comment JSON"));
    assert!(matches!(
        f.call(IssueAction::CommentAdd {
            issue: f.reference("bd-one"),
            body: "Review finding".into()
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    f.version();
    get(&f, "bd-one");
    get(&f, "bd-two");
    f.scope
        .push(Script::output(envelope(serde_json::json!([]))));
    f.scope
        .push(Script::output("lost dependency acknowledgement"));
    assert!(matches!(
        f.call(IssueAction::RelationAdd {
            issue: f.reference("bd-one"),
            kind: RelationshipKind::BlockedBy,
            other: f.reference("bd-two")
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 8);
    assert_eq!(calls.iter().filter(|c| c.args[0] == "comments").count(), 1);
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.args.first().is_some_and(|v| v == "dep")
                && c.args.get(1).is_some_and(|v| v == "add"))
            .count(),
        1
    );
    for call in calls {
        assert!(!matches!(
            call.args[0].as_str(),
            "claim" | "ready" | "heartbeat" | "reclaim" | "sync" | "git"
        ));
    }
}
