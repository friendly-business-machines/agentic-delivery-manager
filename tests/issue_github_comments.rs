#[path = "support/github.rs"]
pub mod github_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use github_fixture::*;
use support::*;
fn comment(id: u64, body: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"issue_url":"https://github.invalid/api/v3/repos/owner/repo/issues/12","body":body,"user":{"id":456,"login":"native-user"},"created_at":"2026-12-01T10:00:00Z"})
}
#[tokio::test]
async fn github_comments_preserve_native_ids_markdown_authors_and_exact_scoped_json_not_progress_templates()
 {
    let f = fixture();
    let body = "--close; literal $(not shell)\n---\n**Review finding.**";
    f.json(200, issue(12));
    f.json(201, comment(705, body));
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: f.reference(12),
            body: body.into(),
        })
        .await,
    );
    let ResultData::Comment(comment) = response.data else {
        panic!()
    };
    assert_eq!(comment.id.as_deref(), Some("705"));
    assert_eq!(comment.body, body);
    assert_eq!(comment.author.unwrap().id, "456");
    let calls = f.fake.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].method, HttpMethod::Post);
    assert!(calls[1].target.as_str().ends_with("/issues/12/comments"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&calls[1].body).unwrap(),
        serde_json::json!({"body":body})
    );
}
#[tokio::test]
async fn github_native_comment_pages_do_not_turn_empty_with_more_into_exhaustion() {
    let f = fixture();
    f.json(200, issue(12));
    f.linked(serde_json::json!([]),"<https://github.invalid/api/v3/repos/Owner/Repo/issues/12/comments?per_page=1&page=2>; rel=\"next\"");
    let response = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference(12),
            page: PageRequest {
                size: 1,
                continuation: None,
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Empty);
    let ResultData::Comments(page) = response.data else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    f.json(200, issue(12));
    f.json(200, serde_json::json!([comment(706, "Native next page")]));
    let ResultData::Comments(page) = result(
        f.call(IssueAction::CommentsList {
            issue: f.reference(12),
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
    assert_eq!(page.items[0].id.as_deref(), Some("706"));
    assert_eq!(page.completeness, Completeness::Complete);
}
#[tokio::test]
async fn github_dependency_and_sub_issue_writes_convert_api_ids_and_keep_blocking_direction_and_parent_distinct()
 {
    for kind in [RelationshipKind::BlockedBy, RelationshipKind::ChildOf] {
        let f = fixture();
        f.json(200, issue(12));
        f.json(200, issue(13));
        f.json(200, serde_json::json!([]));
        f.json(201, issue(13));
        let response = result(
            f.call(IssueAction::RelationAdd {
                issue: f.reference(12),
                kind,
                other: f.reference(13),
            })
            .await,
        );
        let ResultData::Relationship(relation) = response.data else {
            panic!()
        };
        assert_eq!(relation.kind, kind);
        let calls = f.fake.calls();
        assert_eq!(calls.len(), 4);
        let body: serde_json::Value = serde_json::from_slice(&calls[3].body).unwrap();
        if kind == RelationshipKind::BlockedBy {
            assert!(
                calls[3]
                    .target
                    .as_str()
                    .ends_with("/issues/12/dependencies/blocked_by")
            );
            assert_eq!(body, serde_json::json!({"issue_id":9013}));
        } else {
            assert!(calls[3].target.as_str().ends_with("/issues/13/sub_issues"));
            assert_eq!(
                body,
                serde_json::json!({"sub_issue_id":9012,"replace_parent":false})
            );
        }
        assert_eq!(calls[2].method, HttpMethod::Get);
        f.json(200, issue(12));
        f.json(200, issue(13));
        f.json(200, serde_json::json!([]));
        f.json(200, issue(13));
        assert_eq!(
            result(
                f.call(IssueAction::RelationRemove {
                    issue: f.reference(12),
                    relation_id: relation.id
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        let calls = f.fake.calls();
        assert_eq!(calls.len(), 8);
        assert_eq!(calls[7].method, HttpMethod::Delete);
        if kind == RelationshipKind::BlockedBy {
            assert!(
                calls[7]
                    .target
                    .as_str()
                    .ends_with("/issues/12/dependencies/blocked_by/9013")
            );
            assert!(calls[7].body.is_empty());
        } else {
            assert!(calls[7].target.as_str().ends_with("/issues/13/sub_issue"));
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&calls[7].body).unwrap(),
                serde_json::json!({"sub_issue_id":9012})
            );
        }
    }
}
#[tokio::test]
async fn github_relation_collection_explicitly_pages_native_blockers_then_the_independent_parent_resource()
 {
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, serde_json::json!([issue(13)]));
    let ResultData::Relationships(page) = result(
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
    assert_eq!(page.items[0].kind, RelationshipKind::BlockedBy);
    assert_eq!(page.completeness, Completeness::More);
    f.json(200, issue(12));
    f.json(200, issue(14));
    let ResultData::Relationships(page) = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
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
    assert_eq!(page.items[0].kind, RelationshipKind::ChildOf);
    assert_eq!(page.completeness, Completeness::Complete);
    assert!(
        f.fake.calls()[3]
            .target
            .as_str()
            .ends_with("/issues/12/parent")
    );
}
#[tokio::test]
async fn github_absent_optional_endpoints_or_parent_permissions_are_not_false_empty_and_related_is_not_emulated()
 {
    let f = fixture();
    let response = result(
        f.call(IssueAction::RelationAdd {
            issue: f.reference(12),
            kind: RelationshipKind::Related,
            other: f.reference(13),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Unsupported);
    assert!(f.fake.calls().is_empty());
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, issue(13));
    f.json(
        404,
        serde_json::json!({"message":"optional endpoint missing or inaccessible"}),
    );
    let response = result(
        f.call(IssueAction::RelationAdd {
            issue: f.reference(12),
            kind: RelationshipKind::BlockedBy,
            other: f.reference(13),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Unsupported);
    assert_eq!(f.fake.calls().len(), 3);
    assert!(f.fake.calls().iter().all(|c| c.method == HttpMethod::Get));
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, serde_json::json!([]));
    let ResultData::Relationships(page) = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest::default(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    f.json(200, issue(12));
    f.json(
        404,
        serde_json::json!({"message":"parent missing or inaccessible"}),
    );
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: f.reference(12),
            page: PageRequest {
                continuation: page.continuation,
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::NotFound);
    assert_ne!(response.outcome, Outcome::Empty);
}
#[tokio::test]
async fn github_lost_append_or_relationship_acknowledgements_do_not_trigger_replay_or_matching_field_inference()
 {
    let f = fixture();
    f.json(200, issue(12));
    f.fake.push(Script::json(201, "lost comment result"));
    assert!(matches!(
        f.call(IssueAction::CommentAdd {
            issue: f.reference(12),
            body: "Finding".into()
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 2);
    let f = fixture();
    f.json(200, issue(12));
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
    assert_eq!(f.fake.calls().len(), 4);
}
#[test]
fn github_feature_evidence_uses_versioned_native_issue_ids_and_singular_sub_issue_removal_without_forced_reparenting()
 {
    let value: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/github-2026-03-10/source-protocol.json"
    ))
    .unwrap();
    let paths = &value["paths"];
    assert_eq!(
        paths["/repos/{owner}/{repo}/issues/{issue_number}/dependencies/blocked_by"]["post"]["requestBody"]
            ["content"]["application/json"]["schema"]["required"],
        serde_json::json!(["issue_id"])
    );
    assert_eq!(
        paths["/repos/{owner}/{repo}/issues/{issue_number}/sub_issue"]["delete"]["requestBody"]["content"]
            ["application/json"]["schema"]["required"],
        serde_json::json!(["sub_issue_id"])
    );
}
