#[path = "support/gitea.rs"]
pub mod gitea_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use gitea_fixture::*;
use std::collections::BTreeMap;
use support::*;
fn fields() -> CreateFields {
    CreateFields {
        title: "Native issue".into(),
        description: Some("# Native Markdown\n\nBody.".into()),
        status: Some(NativeStatus {
            id: None,
            name: Some("open".into()),
        }),
        labels: vec!["123".into()],
        assignees: vec!["native-user".into()],
        provider_fields: BTreeMap::new(),
    }
}
fn body(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice(&f.fake.calls()[index].body).unwrap()
}
fn before(f: &Fixture) {
    version(f);
    f.json(200, issue(12));
}
#[tokio::test]
async fn gitea_native_create_supports_explicit_closed_boolean_and_numeric_label_ids_in_one_post() {
    let f = fixture();
    version(&f);
    let mut create = fields();
    create.status.as_mut().unwrap().name = Some("closed".into());
    let mut after = issue(12);
    after["state"] = "closed".into();
    f.json(201, after);
    assert_eq!(
        result(f.call(IssueAction::Create { fields: create }).await).outcome,
        Outcome::Succeeded
    );
    assert_eq!(f.fake.calls().len(), 2);
    assert_eq!(f.fake.calls()[1].method, HttpMethod::Post);
    assert_eq!(
        body(&f, 1),
        serde_json::json!({"title":"Native issue","body":"# Native Markdown\n\nBody.","labels":[123],"assignees":["native-user"],"closed":true})
    );
}
#[tokio::test]
async fn gitea_native_patch_uses_201_and_preserves_omission_while_empty_body_and_assignee_array_clear()
 {
    let f = fixture();
    before(&f);
    let mut after = issue(12);
    after["title"] = "Changed".into();
    f.json(201, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    title: Some("Changed".into()),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(body(&f, 2), serde_json::json!({"title":"Changed"}));
    assert_eq!(f.fake.calls()[2].method, HttpMethod::Patch);
    let f = fixture();
    before(&f);
    let mut after = issue(12);
    after["body"] = "".into();
    after["assignees"] = serde_json::Value::Null;
    f.json(201, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    description: FieldPatch::Clear,
                    assignees: Some(CollectionPatch::Set { values: vec![] }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(body(&f, 2), serde_json::json!({"body":"","assignees":[]}));
}
#[tokio::test]
async fn gitea_labels_use_their_dedicated_native_set_add_remove_endpoints_not_an_unsupported_edit_field()
 {
    let f = fixture();
    before(&f);
    f.json(200, serde_json::json!([]));
    let mut after = issue(12);
    after["labels"] = serde_json::json!([]);
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    labels: Some(CollectionPatch::Set { values: vec![] }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(f.fake.calls()[2].method, HttpMethod::Put);
    assert_eq!(body(&f, 2), serde_json::json!({"labels":[]}));
    assert!(
        f.fake.calls()[2]
            .target
            .as_str()
            .ends_with("/issues/12/labels")
    );
    let f = fixture();
    before(&f);
    let labels =
        serde_json::json!([{"id":123,"name":"Native Label"},{"id":321,"name":"New Label"}]);
    f.json(200, labels.clone());
    let mut after = issue(12);
    after["labels"] = labels;
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    labels: Some(CollectionPatch::Delta {
                        add: vec!["321".into()],
                        remove: vec![]
                    }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(f.fake.calls()[2].method, HttpMethod::Post);
    assert_eq!(body(&f, 2), serde_json::json!({"labels":[321]}));
    let f = fixture();
    before(&f);
    f.fake.push(Script::json(204, ""));
    let mut after = issue(12);
    after["labels"] = serde_json::json!([]);
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    labels: Some(CollectionPatch::Delta {
                        add: vec![],
                        remove: vec!["123".into()]
                    }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(f.fake.calls()[2].method, HttpMethod::Delete);
    assert!(
        f.fake.calls()[2]
            .target
            .as_str()
            .ends_with("/issues/12/labels/123")
    );
    assert!(f.fake.calls()[2].body.is_empty());
}
#[tokio::test]
async fn gitea_explicit_native_state_changes_send_only_state_not_workflow_labels_or_completion_hints()
 {
    for state in ["open", "closed"] {
        let f = fixture();
        before(&f);
        let mut after = issue(12);
        after["state"] = state.into();
        f.json(201, after);
        assert_eq!(
            result(
                f.call(IssueAction::Transition {
                    issue: f.reference(12),
                    status: NativeStatus {
                        id: None,
                        name: Some(state.into())
                    }
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        assert_eq!(body(&f, 2), serde_json::json!({"state":state}));
        assert_eq!(f.fake.calls().len(), 3);
    }
}
#[tokio::test]
async fn gitea_unsupported_combined_label_edits_mixed_deltas_or_provider_fields_never_send_a_mutation()
 {
    for patch in [
        IssuePatch {
            title: Some("Title".into()),
            labels: Some(CollectionPatch::Set {
                values: vec!["123".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            labels: Some(CollectionPatch::Delta {
                add: vec!["123".into()],
                remove: vec!["321".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            assignees: Some(CollectionPatch::Delta {
                add: vec!["native-user".into()],
                remove: vec![],
            }),
            ..Default::default()
        },
        IssuePatch {
            provider_fields: BTreeMap::from([(
                "ref".into(),
                FieldPatch::Set(serde_json::json!("main")),
            )]),
            ..Default::default()
        },
    ] {
        let f = fixture();
        version(&f);
        assert_eq!(
            result(
                f.call(IssueAction::Update {
                    issue: f.reference(12),
                    patch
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
async fn gitea_authentication_throttling_and_authoritative_read_permission_are_distinct_from_partial_write_rejection()
 {
    for (status, kind) in [
        (401, ErrorKind::Authentication),
        (429, ErrorKind::Throttled),
    ] {
        let f = fixture();
        before(&f);
        f.json(
            status,
            serde_json::json!({"message":format!("native echoed {TOKEN}")}),
        );
        let response = result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    title: Some("Changed".into()),
                    ..Default::default()
                },
            })
            .await,
        );
        assert_eq!(response.error.unwrap().kind, kind);
    }
    let f = fixture();
    version(&f);
    f.json(403, serde_json::json!({"message":"read denied"}));
    assert_eq!(
        result(
            f.call(IssueAction::Get {
                issue: f.reference(12)
            })
            .await
        )
        .error
        .unwrap()
        .kind,
        ErrorKind::Permission
    );
}
#[tokio::test]
async fn gitea_partial_403_or_create_then_close_412_and_lost_replies_remain_uncertain_without_replay()
 {
    for status in [403, 412] {
        let f = fixture();
        before(&f);
        f.json(
            status,
            serde_json::json!({"message":"title/body may precede later rejection"}),
        );
        assert!(matches!(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    title: Some("Changed".into()),
                    ..Default::default()
                }
            })
            .await,
            IssueCallOutcome::Uncertain { .. }
        ));
        assert_eq!(f.fake.calls().len(), 3);
    }
    let f = fixture();
    version(&f);
    f.json(412,serde_json::json!({"message":"created issue but native close blocked by open dependencies"}));
    let mut create = fields();
    create.status.as_mut().unwrap().name = Some("closed".into());
    assert!(matches!(
        f.call(IssueAction::Create { fields: create }).await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 2);
    let f = fixture();
    before(&f);
    f.fake
        .push(Script::Error(HttpError::possible(HttpErrorKind::Transport)));
    assert!(matches!(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                title: Some("Changed".into()),
                ..Default::default()
            }
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 3);
}
