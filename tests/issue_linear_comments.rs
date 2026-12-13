#[path = "support/linear.rs"]
pub mod linear_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{issues::*, runner::issue_execution::IssueCallOutcome};
use linear_fixture::*;
use support::*;
const OTHER: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const THIRD: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const REL: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
const COMMENT: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
fn native_ref(id: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"identifier":if id==ISSUE {"ADM-12"}else{"ADM-13"},"team":{"id":TEAM}})
}
fn relation(kind: &str, source: &str, target: &str) -> serde_json::Value {
    serde_json::json!({"id":REL,"type":kind,"issue":native_ref(source),"relatedIssue":native_ref(target)})
}
fn comment(body: &str) -> serde_json::Value {
    serde_json::json!({"id":COMMENT,"body":body,"createdAt":"2026-12-01T10:00:00Z","user":{"id":USER,"name":"Native User"},"issue":native_ref(ISSUE)})
}
fn snapshot(
    f: &Fixture,
    out: serde_json::Value,
    inverse: serde_json::Value,
    parent: serde_json::Value,
    truncated: bool,
) {
    let mut row = native_ref(ISSUE);
    row["relations"] = page(
        out,
        truncated,
        if truncated { Some("native-more") } else { None },
    );
    row["inverseRelations"] = page(inverse, false, None);
    row["parent"] = parent;
    f.json(200, serde_json::json!({"data":{"issue":row}}));
}
fn other(f: &Fixture) {
    f.json(200, serde_json::json!({"data":{"issue":issue(OTHER)}}));
}
fn variables(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice::<serde_json::Value>(&f.fake.calls()[index].body).unwrap()["variables"]
        .clone()
}
#[tokio::test]
async fn linear_comments_are_native_uuid_markdown_author_and_issue_attributed_not_automatic_progress()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    let body = "**Review finding**\n---\n\" } not query code";
    f.json(200, serde_json::json!({"data":{"issue":issue(ISSUE)}}));
    f.json(
        200,
        serde_json::json!({"data":{"commentCreate":{"success":true,"comment":comment(body)}}}),
    );
    let response = result(
        f.call(IssueAction::CommentAdd {
            issue: reference(&f, ISSUE),
            body: body.into(),
        })
        .await,
    );
    let ResultData::Comment(comment) = response.data else {
        panic!()
    };
    assert_eq!(comment.id.as_deref(), Some(COMMENT));
    assert_eq!(comment.body, body);
    assert_eq!(comment.author.unwrap().id, USER);
    assert_eq!(
        variables(&f, 1),
        serde_json::json!({"input":{"issueId":ISSUE,"body":body}})
    );
    assert_eq!(f.fake.calls().len(), 2);
    let mut row = native_ref(ISSUE);
    row["comments"] = page(serde_json::json!([comment_value()]), false, None);
    f.json(200, serde_json::json!({"data":{"issue":row}}));
    let ResultData::Comments(page) = result(
        f.call(IssueAction::CommentsList {
            issue: reference(&f, ISSUE),
            page: PageRequest::default(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(page.items[0].id.as_deref(), Some(COMMENT));
}
fn comment_value() -> serde_json::Value {
    comment("Native list body")
}
#[tokio::test]
async fn linear_blocked_by_reverses_native_blocks_source_and_related_retains_its_native_relation_uuid()
 {
    for kind in [RelationshipKind::BlockedBy, RelationshipKind::Related] {
        let f = fixture(LinearAuthentication::ApiKey);
        snapshot(
            &f,
            serde_json::json!([]),
            serde_json::json!([]),
            serde_json::Value::Null,
            false,
        );
        other(&f);
        let (native, source, target) = if kind == RelationshipKind::BlockedBy {
            ("blocks", OTHER, ISSUE)
        } else {
            ("related", ISSUE, OTHER)
        };
        f.json(200,serde_json::json!({"data":{"issueRelationCreate":{"success":true,"issueRelation":relation(native,source,target)}}}));
        let response = result(
            f.call(IssueAction::RelationAdd {
                issue: reference(&f, ISSUE),
                kind,
                other: reference(&f, OTHER),
            })
            .await,
        );
        let ResultData::Relationship(edge) = response.data else {
            panic!()
        };
        assert_eq!(edge.id, REL);
        assert_eq!(edge.kind, kind);
        assert_eq!(
            variables(&f, 2),
            serde_json::json!({"input":{"issueId":source,"relatedIssueId":target,"type":native}})
        );
        assert_eq!(f.fake.calls().len(), 3);
        f.json(
            200,
            serde_json::json!({"data":{"issueRelation":relation(native,source,target)}}),
        );
        f.json(
            200,
            serde_json::json!({"data":{"issueRelationDelete":{"success":true,"entityId":REL}}}),
        );
        assert_eq!(
            result(
                f.call(IssueAction::RelationRemove {
                    issue: reference(&f, ISSUE),
                    relation_id: edge.id
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        assert_eq!(variables(&f, 4), serde_json::json!({"id":REL}));
    }
}
#[tokio::test]
async fn linear_parent_field_operations_are_not_blocks_links_and_do_not_transfer_an_existing_other_parent()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    snapshot(
        &f,
        serde_json::json!([]),
        serde_json::json!([]),
        serde_json::Value::Null,
        false,
    );
    other(&f);
    let mut after = issue(ISSUE);
    after["parent"] = native_ref(OTHER);
    f.json(
        200,
        serde_json::json!({"data":{"issueUpdate":{"success":true,"issue":after}}}),
    );
    let response = result(
        f.call(IssueAction::RelationAdd {
            issue: reference(&f, ISSUE),
            kind: RelationshipKind::ChildOf,
            other: reference(&f, OTHER),
        })
        .await,
    );
    let ResultData::Relationship(edge) = response.data else {
        panic!()
    };
    assert_eq!(edge.kind, RelationshipKind::ChildOf);
    assert_eq!(
        variables(&f, 2),
        serde_json::json!({"id":ISSUE,"input":{"parentId":OTHER}})
    );
    assert_ne!(edge.id, REL);
    snapshot(
        &f,
        serde_json::json!([]),
        serde_json::json!([]),
        native_ref(OTHER),
        false,
    );
    f.json(
        200,
        serde_json::json!({"data":{"issueUpdate":{"success":true,"issue":issue(ISSUE)}}}),
    );
    assert_eq!(
        result(
            f.call(IssueAction::RelationRemove {
                issue: reference(&f, ISSUE),
                relation_id: edge.id
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(
        variables(&f, 4),
        serde_json::json!({"id":ISSUE,"input":{"parentId":null}})
    );
    let f = fixture(LinearAuthentication::ApiKey);
    snapshot(
        &f,
        serde_json::json!([]),
        serde_json::json!([]),
        native_ref(THIRD),
        false,
    );
    other(&f);
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: reference(&f, ISSUE),
                kind: RelationshipKind::ChildOf,
                other: reference(&f, OTHER)
            })
            .await
        )
        .outcome,
        Outcome::Conflict
    );
    assert_eq!(f.fake.calls().len(), 2);
}
#[tokio::test]
async fn linear_relationship_pages_preserve_both_native_blocking_directions_and_an_independent_parent_phase()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    let mut row = native_ref(ISSUE);
    row["inverseRelations"] = page(
        serde_json::json!([relation("blocks", OTHER, ISSUE)]),
        false,
        None,
    );
    f.json(200, serde_json::json!({"data":{"issue":row}}));
    let ResultData::Relationships(first) = result(
        f.call(IssueAction::RelationsList {
            issue: reference(&f, ISSUE),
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
    assert_eq!(
        first.items[0].issue.native,
        NativeIssueId::Linear {
            id: ISSUE.into(),
            identifier: Some("ADM-12".into())
        }
    );
    assert_eq!(first.items[0].kind, RelationshipKind::BlockedBy);
    let mut row = native_ref(ISSUE);
    row["relations"] = page(
        serde_json::json!([relation("blocks", ISSUE, OTHER)]),
        false,
        None,
    );
    f.json(200, serde_json::json!({"data":{"issue":row}}));
    let ResultData::Relationships(second) = result(
        f.call(IssueAction::RelationsList {
            issue: reference(&f, ISSUE),
            page: PageRequest {
                size: 1,
                continuation: first.continuation,
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(
        second.items[0].issue.native,
        NativeIssueId::Linear {
            id: OTHER.into(),
            identifier: Some("ADM-13".into())
        }
    );
    assert_eq!(
        second.items[0].other.native,
        NativeIssueId::Linear {
            id: ISSUE.into(),
            identifier: Some("ADM-12".into())
        }
    );
    let mut row = native_ref(ISSUE);
    row["parent"] = serde_json::Value::Null;
    f.json(200, serde_json::json!({"data":{"issue":row}}));
    let response = result(
        f.call(IssueAction::RelationsList {
            issue: reference(&f, ISSUE),
            page: PageRequest {
                size: 1,
                continuation: second.continuation,
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Empty);
    let ResultData::Relationships(last) = response.data else {
        panic!()
    };
    assert_eq!(last.completeness, Completeness::Complete);
    assert_eq!(f.fake.calls().len(), 3);
}
#[tokio::test]
async fn linear_duplicate_merge_or_conflicting_native_upserts_are_not_exposed_as_ordinary_related_links()
 {
    for kind in ["duplicate", "similar", "blocks"] {
        let f = fixture(LinearAuthentication::ApiKey);
        snapshot(
            &f,
            serde_json::json!([relation(kind, ISSUE, OTHER)]),
            serde_json::json!([]),
            serde_json::Value::Null,
            false,
        );
        other(&f);
        assert_eq!(
            result(
                f.call(IssueAction::RelationAdd {
                    issue: reference(&f, ISSUE),
                    kind: RelationshipKind::Related,
                    other: reference(&f, OTHER)
                })
                .await
            )
            .outcome,
            Outcome::Conflict
        );
        assert_eq!(f.fake.calls().len(), 2);
    }
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(
        200,
        serde_json::json!({"data":{"issueRelation":relation("duplicate",ISSUE,OTHER)}}),
    );
    assert_eq!(
        result(
            f.call(IssueAction::RelationRemove {
                issue: reference(&f, ISSUE),
                relation_id: REL.into()
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 1);
    let f = fixture(LinearAuthentication::ApiKey);
    snapshot(
        &f,
        serde_json::json!([]),
        serde_json::json!([]),
        serde_json::Value::Null,
        true,
    );
    other(&f);
    assert_eq!(
        result(
            f.call(IssueAction::RelationAdd {
                issue: reference(&f, ISSUE),
                kind: RelationshipKind::Related,
                other: reference(&f, OTHER)
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 2);
}
#[tokio::test]
async fn linear_unknown_comment_and_relationship_mutations_remain_uncertain_without_replay() {
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(200, serde_json::json!({"data":{"issue":issue(ISSUE)}}));
    f.json(200,serde_json::json!({"data":{"commentCreate":{"success":false,"comment":comment("Finding")}}}));
    assert!(matches!(
        f.call(IssueAction::CommentAdd {
            issue: reference(&f, ISSUE),
            body: "Finding".into()
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 2);
    let f = fixture(LinearAuthentication::ApiKey);
    snapshot(
        &f,
        serde_json::json!([]),
        serde_json::json!([]),
        serde_json::Value::Null,
        false,
    );
    other(&f);
    f.json(
        200,
        serde_json::json!({"data":{"issueRelationCreate":{"success":true}}}),
    );
    assert!(matches!(
        f.call(IssueAction::RelationAdd {
            issue: reference(&f, ISSUE),
            kind: RelationshipKind::Related,
            other: reference(&f, OTHER)
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 3);
}
#[test]
fn linear_pinned_native_relation_schema_explicitly_documents_direction_reuse_replacement_and_duplicate_merge_unmerge()
 {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/linear-schema/source-protocol.json")).unwrap();
    let snippets = value["excerpts"].as_array().unwrap();
    assert!(snippets.iter().any(|s| {
        s["text"]
            .as_str()
            .unwrap()
            .contains("A duplicate relation also merges the source issue into the target")
    }));
    assert!(snippets.iter().any(|s| {
        s["text"]
            .as_str()
            .unwrap()
            .contains("Removing a duplicate relation also runs the unmerge behavior")
    }));
}
