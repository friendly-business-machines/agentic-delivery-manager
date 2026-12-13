#[path = "support/gitlab.rs"]
pub mod gitlab_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use gitlab_fixture::*;
use support::*;
const BASE: &str = "https://gitlab.invalid/root/api/v4";
fn before(f: &Fixture) {
    project(f);
    f.json(200, issue(12));
}
fn note(system: bool, body: &str) -> serde_json::Value {
    serde_json::json!({"id":705,"body":body,"author":{"id":456,"username":"native-user"},"created_at":"2026-12-01T10:00:00Z","system":system,"noteable_id":9012,"noteable_iid":12,"noteable_type":"Issue","project_id":42})
}
fn detail(kind: &str, reverse: bool) -> serde_json::Value {
    serde_json::json!({"id":77,"source_issue":issue(if reverse{13}else{12}),"target_issue":issue(if reverse{12}else{13}),"link_type":kind})
}
fn version(f: &Fixture, value: &str) {
    f.json(200, serde_json::json!({"version":value,"enterprise":true}));
}
fn body(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice(&f.fake.calls()[index].body).unwrap()
}
#[tokio::test]
async fn gitlab_notes_keep_native_comment_identity_markdown_author_and_system_note_metadata() {
    let f = fixture("42", BASE);
    before(&f);
    let text = "**Review finding**\n---\nNative Markdown.";
    f.json(201, note(false, text));
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: f.reference(12),
            body: text.into(),
        })
        .await,
    );
    let ResultData::Comment(comment) = response.data else {
        panic!()
    };
    assert_eq!(comment.id.as_deref(), Some("705"));
    assert_eq!(comment.body, text);
    assert!(!comment.system);
    assert_eq!(body(&f, 2), serde_json::json!({"body":text}));
    assert!(
        f.fake.calls()[2]
            .target
            .as_str()
            .ends_with("/issues/12/notes")
    );
    before(&f);
    terminal(&f, serde_json::json!([note(true, "native state event")]));
    let ResultData::Comments(page) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference(12),
            page: PageRequest::default(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert!(page.items[0].system);
    assert_eq!(page.items[0].author.as_ref().unwrap().id, "456");
    assert_eq!(page.completeness, Completeness::Complete);
}
#[tokio::test]
async fn gitlab_quick_action_and_substitution_lines_reject_before_http_without_literal_body_rewriting()
 {
    for text in [
        "Review\n/close",
        "/assign @person",
        "\r/label ~label",
        "```\n/close\n```",
        "/shrug",
    ] {
        let f = fixture("42", BASE);
        let response = result(
            f.call(IssueAction::CommentAdd {
                issue: f.reference(12),
                body: text.into(),
            })
            .await,
        );
        assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
        assert!(f.fake.calls().is_empty());
    }
}
#[tokio::test]
async fn gitlab_native_link_ids_and_canonical_block_direction_are_not_confused_with_iids_or_parent_edges()
 {
    for kind in [RelationshipKind::BlockedBy, RelationshipKind::Related] {
        let f = fixture("42", BASE);
        before(&f);
        f.json(200, issue(13));
        version(&f, "18.9.0-ee");
        f.json(200, serde_json::json!([]));
        let response_detail = detail(
            if kind == RelationshipKind::BlockedBy {
                "blocks"
            } else {
                "relates_to"
            },
            kind == RelationshipKind::BlockedBy,
        );
        f.json(201, response_detail.clone());
        let response = result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind,
                other: f.reference(13),
            })
            .await,
        );
        let ResultData::Relationship(edge) = response.data else {
            panic!()
        };
        assert_eq!(edge.id, "77");
        assert_eq!(edge.kind, kind);
        assert_eq!(
            edge.issue.native,
            NativeIssueId::Number {
                number: 12,
                api_id: Some("9012".into())
            }
        );
        assert_eq!(
            body(&f, 5),
            serde_json::json!({"target_project_id":42,"target_issue_iid":13,"link_type":if kind==RelationshipKind::BlockedBy{"is_blocked_by"}else{"relates_to"}})
        );
        assert_eq!(f.fake.calls().len(), 6);
        before(&f);
        version(&f, "18.9.0-ee");
        f.json(200, response_detail.clone());
        f.json(200, response_detail);
        assert_eq!(
            result(
                f.call(IssueAction::RelationRemove {
                    issue: f.reference(12),
                    relation_id: edge.id
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        let calls = f.fake.calls();
        assert_eq!(calls.len(), 11);
        assert_eq!(calls[10].method, HttpMethod::Delete);
        assert!(calls[10].target.as_str().ends_with("/issues/12/links/77"));
        assert!(calls[10].body.is_empty());
    }
    let f = fixture("42", BASE);
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind: RelationshipKind::ChildOf,
                other: f.reference(13)
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert!(f.fake.calls().is_empty());
}
#[tokio::test]
async fn gitlab_unpaginated_native_link_arrays_have_explicit_local_windows_and_both_blocking_directions()
 {
    let f = fixture("42", BASE);
    let mut blocked = issue(13);
    blocked["issue_link_id"] = 77.into();
    blocked["link_type"] = "is_blocked_by".into();
    let mut blocking = issue(14);
    blocking["issue_link_id"] = 78.into();
    blocking["link_type"] = "blocks".into();
    let mut related = issue(15);
    related["issue_link_id"] = 79.into();
    related["link_type"] = "relates_to".into();
    let rows = serde_json::json!([blocked, blocking, related]);
    before(&f);
    f.json(200, rows.clone());
    let ResultData::Relationships(first) = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest {
                size: 2,
                continuation: None,
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(
        first.items[0].issue.native,
        NativeIssueId::Number {
            number: 12,
            api_id: Some("9012".into())
        }
    );
    assert_eq!(
        first.items[1].issue.native,
        NativeIssueId::Number {
            number: 14,
            api_id: Some("9014".into())
        }
    );
    assert_eq!(first.completeness, Completeness::More);
    assert!(
        f.fake.calls()[2]
            .target
            .as_str()
            .ends_with("/issues/12/links")
    );
    before(&f);
    f.json(200, rows);
    let ResultData::Relationships(last) = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest {
                size: 2,
                continuation: first.continuation,
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(last.items[0].kind, RelationshipKind::Related);
    assert_eq!(last.completeness, Completeness::Complete);
}
#[tokio::test]
async fn gitlab_link_version_or_endpoint_unavailability_is_scoped_and_never_triggers_fallback_writes()
 {
    let f = fixture("42", BASE);
    before(&f);
    f.json(200, issue(13));
    version(&f, "18.8.9-ee");
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind: RelationshipKind::Related,
                other: f.reference(13)
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 4);
    assert!(f.fake.calls().iter().all(|c| c.method == HttpMethod::Get));
    let f = fixture("42", BASE);
    before(&f);
    f.json(200, issue(13));
    version(&f, "18.9.0-ee");
    f.json(
        404,
        serde_json::json!({"message":"optional links missing or inaccessible"}),
    );
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind: RelationshipKind::Related,
                other: f.reference(13)
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 5);
    let f = fixture("42", BASE);
    before(&f);
    f.json(200, issue(13));
    version(&f, "18.9.0-ee");
    f.json(200, serde_json::json!([]));
    f.json(
        403,
        serde_json::json!({"message":"edition/permission denied"}),
    );
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind: RelationshipKind::BlockedBy,
                other: f.reference(13)
            })
            .await
        )
        .error
        .unwrap()
        .kind,
        ErrorKind::Permission
    );
    assert_eq!(f.fake.calls().len(), 6);
}
#[tokio::test]
async fn gitlab_lost_note_or_native_link_acknowledgement_is_not_replaced_by_matching_fields_or_another_send()
 {
    let f = fixture("42", BASE);
    before(&f);
    f.fake.push(Script::json(201, "lost note JSON"));
    assert!(matches!(
        f.call(IssueAction::CommentAdd {
            issue: f.reference(12),
            body: "Finding".into()
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 3);
    let f = fixture("42", BASE);
    before(&f);
    f.json(200, issue(13));
    version(&f, "18.9.0-ee");
    f.json(200, serde_json::json!([]));
    let mut response = detail("relates_to", false);
    response.as_object_mut().unwrap().remove("id");
    f.json(201, response);
    assert!(matches!(
        f.call(IssueAction::RelationAdd {
            issue: f.reference(12),
            kind: RelationshipKind::Related,
            other: f.reference(13)
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 6);
}
#[test]
fn gitlab_native_source_evidence_distinguishes_unpaginated_links_and_quick_actions_before_note_save()
 {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/gitlab-rest-v4/source-protocol.json")).unwrap();
    let excerpts = v["excerpts"].as_array().unwrap();
    assert!(excerpts.iter().any(|e| {
        e["path"] == "lib/api/issue_links.rb"
            && e["text"]
                .as_str()
                .unwrap()
                .contains("present related_issues")
    }));
    assert!(excerpts.iter().any(|e| {
        e["path"] == "app/services/notes/create_service.rb"
            && e["text"]
                .as_str()
                .unwrap()
                .contains("before** we save the note")
    }));
    assert!(
        excerpts
            .iter()
            .any(|e| e["path"] == "lib/api/entities/issue_link.rb"
                && e["text"].as_str().unwrap().contains("18.9"))
    );
}
