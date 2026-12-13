#[path = "support/backlog.rs"]
mod backlog;
use agentic_delivery_manager::{
    issues::{process::fake::Script, *},
    runner::issue_execution::IssueCallOutcome,
};
pub use backlog::*;
fn comment(index: u64, body: &str) -> serde_json::Value {
    serde_json::json!({"index":index,"body":body,"author":"@reviewer","createdAt":"2026-12-01T10:00:00Z"})
}
fn plain() -> String {
    format!(
        "File: /selected/backlog/tasks/TASK-1 - title.md\n\nTask TASK-1 - A native task\n{}\n",
        "=".repeat(50)
    )
}
#[tokio::test]
async fn native_comments_are_paged_as_append_only_task_indices_with_author_labels_and_markdown() {
    let f = Fixture::new(SAFE_CONFIG);
    let mut native = task("TASK-1");
    native["comments"] =
        serde_json::json!([comment(2, "**First**"), comment(7, "Second\n\nParagraph")]);
    let body = view(native);
    f.script(&body);
    let page = PageRequest {
        size: 1,
        continuation: None,
    };
    let ResultData::Comments(first) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference("TASK-1"),
            page: page.clone(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(first.completeness, Completeness::More);
    assert_eq!(first.items[0].id.as_deref(), Some("2"));
    assert_eq!(first.items[0].author.as_ref().unwrap().name, "@reviewer");
    assert_eq!(first.items[0].body, "**First**");
    f.script(&body);
    let ResultData::Comments(second) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference("TASK-1"),
            page: PageRequest {
                continuation: first.continuation,
                ..page
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(second.completeness, Completeness::Complete);
    assert_eq!(second.items[0].id.as_deref(), Some("7"));
    assert!(!second.items[0].system);
    assert_eq!(f.scope.calls().len(), 4);
}
#[tokio::test]
async fn comment_add_uses_native_comment_append_not_description_or_notes_and_verifies_the_new_index()
 {
    let f = Fixture::new(SAFE_CONFIG);
    let body = "--status=Done; $(not a shell)\n\n**Review approved.**";
    let mut before = task("TASK-1");
    before["comments"] = serde_json::json!([comment(1, "Existing")]);
    let mut after = before.clone();
    after["comments"] = serde_json::json!([comment(1, "Existing"), comment(2, body)]);
    f.scope.push(Script::output("1.57.4"));
    f.scope.push(Script::output(view(before)));
    f.scope.push(Script::output(plain()));
    f.scope.push(Script::output(view(after)));
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: f.reference("TASK-1"),
            body: body.into(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Comment(added) = response.data else {
        panic!()
    };
    assert_eq!(added.id.as_deref(), Some("2"));
    assert_eq!(added.body, body);
    assert_eq!(added.issue, f.reference("TASK-1"));
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls[2].args.contains(&format!("--comment={body}")));
    assert!(
        !calls[2]
            .args
            .iter()
            .any(|arg| arg.starts_with("--description=")
                || arg.starts_with("--notes=")
                || arg.starts_with("--append-notes="))
    );
}
#[tokio::test]
async fn backlog_comments_changed_by_native_normalization_reject_before_task_reads_or_mutation() {
    for body in [
        "    # Code, not a heading",
        "\tcode()",
        "\nReview",
        "Review\n",
        "Review ",
        "Review\r\n\r\nMore",
        "\u{feff}Review",
        "Review\u{a0}",
        "Review\u{2028}",
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        f.scope.push(Script::output("1.57.4"));
        let response = result(
            f.call(IssueAction::CommentAdd {
                issue: f.reference("TASK-1"),
                body: body.into(),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Failed);
        assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
        let calls = f.scope.calls();
        assert_eq!(
            calls.len(),
            1,
            "lossy input must not launch a task read or write"
        );
        assert_eq!(calls[0].args, ["--version"]);
    }
}
#[tokio::test]
async fn backlog_faithful_comment_markdown_retains_interior_indentation_newlines_and_hard_breaks() {
    let f = Fixture::new(SAFE_CONFIG);
    let body = "Review finding\n\n    # This stays code\n\nParagraph  \ncontinued.";
    let before = task("TASK-1");
    let mut after = before.clone();
    after["comments"] = serde_json::json!([comment(1, body)]);
    f.scope.push(Script::output("1.57.4"));
    f.scope.push(Script::output(view(before)));
    f.scope.push(Script::output(plain()));
    f.scope.push(Script::output(view(after)));
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: f.reference("TASK-1"),
            body: body.into(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Comment(added) = response.data else {
        panic!("native comment required")
    };
    assert_eq!(added.body, body);
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls[2].args.contains(&format!("--comment={body}")));
}
#[tokio::test]
async fn every_native_reserved_comment_marker_or_delimiter_rejects_before_the_mutation() {
    for body in [
        "before\n---\nafter",
        "before\r\n  ---\r\nafter",
        "<!-- COMMENTS:BEGIN -->",
        "prefix <!--\tcomment:payload -->",
        "before\u{2028}---\u{2029}after",
        "before\n\u{feff}---\u{feff}\nafter",
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        f.scope.push(Script::output("1.57.4"));
        let response = result(
            f.call(IssueAction::CommentAdd {
                issue: f.reference("TASK-1"),
                body: body.into(),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Failed);
        assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
        assert_eq!(f.scope.calls().len(), 1);
    }
}
#[tokio::test]
async fn matching_comment_fields_or_concurrent_new_indices_do_not_replace_an_attributable_append_receipt()
 {
    for lost in [true, false] {
        let f = Fixture::new(SAFE_CONFIG);
        let before = task("TASK-1");
        let mut after = before.clone();
        after["comments"] = serde_json::json!([comment(1, "Review"), comment(2, "Concurrent")]);
        f.scope.push(Script::output("1.57.4"));
        f.scope.push(Script::output(view(before)));
        f.scope.push(Script::output(if lost {
            "lost native acknowledgement".into()
        } else {
            plain()
        }));
        f.scope.push(Script::output(view(after)));
        let response = f
            .call(IssueAction::CommentAdd {
                issue: f.reference("TASK-1"),
                body: "Review".into(),
            })
            .await;
        assert!(matches!(response, IssueCallOutcome::Uncertain { .. }));
        let calls = f.scope.calls();
        assert_eq!(calls.len(), if lost { 3 } else { 4 });
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.args.iter().any(|arg| arg.starts_with("--comment=")))
                .count(),
            1
        );
    }
}
#[tokio::test]
async fn native_dependency_fields_preserve_blocked_by_direction_and_parent_separation_not_derived_graph_edges()
 {
    let f = Fixture::new(SAFE_CONFIG);
    let mut native = task("TASK-1");
    native["dependencies"] = serde_json::json!(["TASK-2"]);
    native["parentTaskId"] = "TASK-3".into();
    f.script(&view(native));
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference("TASK-1"),
            page: PageRequest::default(),
        })
        .await,
    );
    let ResultData::Relationships(page) = response.data else {
        panic!()
    };
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].kind, RelationshipKind::BlockedBy);
    assert_eq!(page.items[0].id, "dependencies:TASK-2");
    assert_eq!(page.items[0].issue, f.reference("TASK-1"));
    assert_eq!(page.items[0].other, f.reference("TASK-2"));
    assert_eq!(page.items[1].kind, RelationshipKind::ChildOf);
    assert_eq!(page.items[1].other, f.reference("TASK-3"));
    assert!(!serde_json::to_string(&page).unwrap().contains("task-99"));
}
#[tokio::test]
async fn replacing_a_native_dependency_list_is_never_disguised_as_incremental_add_or_remove() {
    let f = Fixture::new(SAFE_CONFIG);
    for action in [
        IssueAction::RelationAdd {
            issue: f.reference("TASK-1"),
            kind: RelationshipKind::BlockedBy,
            other: f.reference("TASK-2"),
        },
        IssueAction::RelationRemove {
            issue: f.reference("TASK-1"),
            relation_id: "dependencies:TASK-2".into(),
        },
    ] {
        f.scope.push(Script::output("1.57.4"));
        let response = result(f.call(action).await);
        assert_eq!(response.outcome, Outcome::Unsupported);
        assert!(
            response
                .error
                .unwrap()
                .message
                .contains("replaces the whole dependency list")
        );
    }
    assert_eq!(f.scope.calls().len(), 2);
    assert!(f.scope.calls().iter().all(|c| c.args == ["--version"]));
}
