#[path = "support/gitea.rs"]
pub mod gitea_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use gitea_fixture::*;
use support::*;
fn before(f: &Fixture) {
    version(f);
    f.json(200, issue(12));
}
fn comment(body: &str) -> serde_json::Value {
    serde_json::json!({"id":705,"body":body,"user":{"id":456,"login":"native-user"},"issue_url":"https://gitea.invalid/root/owner/repo/issues/12","pull_request_url":"","created_at":"2026-12-01T10:00:00Z"})
}
fn body(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice(&f.fake.calls()[index].body).unwrap()
}
#[tokio::test]
async fn gitea_comments_keep_native_ids_markdown_and_html_issue_url_not_an_assumed_api_url() {
    let f = fixture();
    before(&f);
    let text = "/close\n**Literal Gitea Markdown**\n---";
    f.json(201, comment(text));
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
    assert_eq!(f.fake.calls().len(), 3);
    before(&f);
    terminal(&f, serde_json::json!([comment_value()]));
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
    assert_eq!(page.items[0].author.as_ref().unwrap().id, "456");
}
fn comment_value() -> serde_json::Value {
    comment("Native list body")
}
#[tokio::test]
async fn gitea_dependency_mutations_use_qualified_native_indices_and_actual_release_delete_201() {
    let f = fixture();
    before(&f);
    f.json(200, issue(13));
    f.json(200, serde_json::json!([]));
    f.json(201, issue(12));
    let response = result(
        f.call(IssueAction::RelationAdd {
            issue: f.reference(12),
            kind: RelationshipKind::BlockedBy,
            other: f.reference(13),
        })
        .await,
    );
    let ResultData::Relationship(edge) = response.data else {
        panic!()
    };
    assert_eq!(edge.kind, RelationshipKind::BlockedBy);
    assert_eq!(
        edge.other.native,
        NativeIssueId::Number {
            number: 13,
            api_id: Some("9013".into())
        }
    );
    assert_eq!(
        body(&f, 4),
        serde_json::json!({"owner":"Owner","repo":"Repo","index":13})
    );
    assert!(
        f.fake.calls()[4]
            .target
            .as_str()
            .ends_with("/issues/12/dependencies")
    );
    assert_eq!(f.fake.calls()[4].method, HttpMethod::Post);
    before(&f);
    f.json(200, issue(13));
    f.json(200, serde_json::json!([]));
    f.json(201, issue(12));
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
    assert_eq!(f.fake.calls()[9].method, HttpMethod::Delete);
    assert_eq!(
        body(&f, 9),
        serde_json::json!({"owner":"Owner","repo":"Repo","index":13})
    );
    assert_eq!(f.fake.calls().len(), 10);
}
#[tokio::test]
async fn gitea_dependency_page_addresses_are_native_probes_not_fabricated_exhaustion_or_automatic_scans()
 {
    let f = fixture();
    before(&f);
    f.json(200, serde_json::json!([issue(13)]));
    let ResultData::Relationships(first) = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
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
    assert_eq!(first.items[0].kind, RelationshipKind::BlockedBy);
    assert!(matches!(
        first.completeness,
        Completeness::Incomplete { .. }
    ));
    before(&f);
    f.json(200, serde_json::json!([]));
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest {
                size: 1,
                continuation: first.continuation,
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Empty);
    let ResultData::Relationships(page) = response.data else {
        panic!()
    };
    assert!(matches!(page.completeness, Completeness::Incomplete { .. }));
    assert!(page.continuation.is_some());
    let calls = f.fake.calls();
    assert_eq!(calls.len(), 6);
    let url = url::Url::parse(calls[5].target.as_str()).unwrap();
    assert!(url.query_pairs().any(|(k, v)| k == "page" && v == "2"));
}
#[tokio::test]
async fn gitea_disabled_dependency_api_and_unavailable_related_parent_kinds_never_use_comment_or_label_emulation()
 {
    let f = fixture();
    before(&f);
    f.json(404, serde_json::json!({"message":"dependencies disabled"}));
    assert_eq!(
        result(
            f.call(IssueAction::RelationsList {
                issue: f.reference(12),
                page: PageRequest::default()
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 3);
    for kind in [RelationshipKind::Related, RelationshipKind::ChildOf] {
        let f = fixture();
        version(&f);
        assert_eq!(
            result(
                f.call(IssueAction::RelationAdd {
                    issue: f.reference(12),
                    kind,
                    other: f.reference(13)
                })
                .await
            )
            .outcome,
            Outcome::Unsupported
        );
        assert_eq!(f.fake.calls().len(), 1);
    }
}
#[tokio::test]
async fn gitea_foreign_dependency_references_and_native_redacted_placeholders_are_not_requalified_or_inferred_absent()
 {
    let f = fixture();
    version(&f);
    let mut other = f.reference(13);
    other.scope = IssueScope::Repository {
        owner: "Elsewhere".into(),
        repository: "Other".into(),
    };
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind: RelationshipKind::BlockedBy,
                other
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 1);
    let f = fixture();
    before(&f);
    f.json(200, serde_json::json!([{}]));
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest::default(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert_ne!(response.outcome, Outcome::Empty);
}
#[tokio::test]
async fn gitea_lost_native_append_and_dependency_results_do_not_trigger_replay_or_current_field_proof()
 {
    let f = fixture();
    before(&f);
    f.fake.push(Script::json(201, "lost native comment"));
    assert!(matches!(
        f.call(IssueAction::CommentAdd {
            issue: f.reference(12),
            body: "Finding".into()
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 3);
    let f = fixture();
    before(&f);
    f.json(200, issue(13));
    f.json(200, serde_json::json!([]));
    f.fake
        .push(Script::Error(HttpError::possible(HttpErrorKind::Transport)));
    assert!(matches!(
        f.call(IssueAction::RelationAdd {
            issue: f.reference(12),
            kind: RelationshipKind::BlockedBy,
            other: f.reference(13)
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 5);
}
#[test]
fn gitea_source_evidence_records_schema_source_status_disagreement_and_native_comment_html_url_semantics()
 {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/gitea-v1.24.0/source-protocol.json")).unwrap();
    assert!(v["paths"]["/repos/{owner}/{repo}/issues/{index}/dependencies"]["delete"]["responses"]["200"].is_object());
    let snippets = v["excerpts"].as_array().unwrap();
    assert!(snippets.iter().any(|e| {
        e["text"]
            .as_str()
            .unwrap()
            .contains("ctx.JSON(http.StatusCreated, convert.ToAPIIssue(ctx, ctx.Doer, target))")
    }));
    assert!(snippets.iter().any(|e| {
        e["path"] == "models/issues/comment.go"
            && e["text"]
                .as_str()
                .unwrap()
                .contains("return c.Issue.HTMLURL()")
    }));
}
