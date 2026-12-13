#[path = "support/github.rs"]
pub mod github_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use github_fixture::*;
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
        labels: vec!["native-label".into()],
        assignees: vec!["native-user".into()],
        provider_fields: BTreeMap::new(),
    }
}
fn payload(call: &RecordedCall) -> serde_json::Value {
    serde_json::from_slice(&call.body).unwrap()
}
#[tokio::test]
async fn github_create_uses_one_native_post_and_qualified_api_attribution_not_a_followup_search_or_close()
 {
    let f = fixture();
    f.json(201, issue(12));
    let response = result(f.call(IssueAction::Create { fields: fields() }).await);
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, HttpMethod::Post);
    assert_eq!(
        calls[0].target.as_str(),
        "https://github.invalid/api/v3/repos/Owner/Repo/issues"
    );
    assert_eq!(
        payload(&calls[0]),
        serde_json::json!({"title":"Native issue","body":"# Native Markdown\n\nBody.","labels":["native-label"],"assignees":["native-user"]})
    );
    let ResultData::Issue(record) = response.data else {
        panic!()
    };
    assert_eq!(
        record.reference.native,
        NativeIssueId::Number {
            number: 12,
            api_id: Some("9012".into())
        }
    );
}
#[tokio::test]
async fn github_omitted_fields_stay_absent_from_patch_while_explicit_clear_and_replace_are_native_values()
 {
    let f = fixture();
    f.json(200, issue(12));
    let mut after = issue(12);
    after["title"] = "Changed title".into();
    f.json(200, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                title: Some("Changed title".into()),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    assert_eq!(
        payload(&f.fake.calls()[1]),
        serde_json::json!({"title":"Changed title"})
    );
    let f = fixture();
    f.json(200, issue(12));
    let mut after = issue(12);
    after["body"] = serde_json::Value::Null;
    after["labels"] = serde_json::json!([]);
    after["assignees"] = serde_json::json!([]);
    f.json(200, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                description: FieldPatch::Clear,
                labels: Some(CollectionPatch::Set { values: vec![] }),
                assignees: Some(CollectionPatch::Set { values: vec![] }),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    assert_eq!(
        payload(&f.fake.calls()[1]),
        serde_json::json!({"body":null,"labels":[],"assignees":[]})
    );
}
#[tokio::test]
async fn github_only_explicit_native_open_closed_transitions_send_state_not_preview_status_or_lifecycle_hints()
 {
    for state in ["open", "closed"] {
        let f = fixture();
        f.json(200, issue(12));
        let mut after = issue(12);
        after["state"] = state.into();
        f.json(200, after);
        let response = result(
            f.call(IssueAction::Transition {
                issue: f.reference(12),
                status: NativeStatus {
                    id: None,
                    name: Some(state.into()),
                },
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        assert_eq!(
            payload(&f.fake.calls()[1]),
            serde_json::json!({"state":state})
        );
        assert_eq!(f.fake.calls().len(), 2);
    }
}
#[tokio::test]
async fn github_native_label_and_assignee_deltas_never_become_whole_collection_read_modify_write() {
    let f = fixture();
    f.json(200, issue(12));
    f.json(
        200,
        serde_json::json!([{"id":123,"name":"native-label"},{"id":321,"name":"new-label"}]),
    );
    let mut after = issue(12);
    after["labels"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id":321,"name":"new-label"}));
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    labels: Some(CollectionPatch::Delta {
                        add: vec!["new-label".into()],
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
    assert_eq!(f.fake.calls()[1].method, HttpMethod::Post);
    assert!(
        f.fake.calls()[1]
            .target
            .as_str()
            .ends_with("/issues/12/labels")
    );
    assert_eq!(
        payload(&f.fake.calls()[1]),
        serde_json::json!({"labels":["new-label"]})
    );
    assert_eq!(f.fake.calls().len(), 3);
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, serde_json::json!([]));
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
                        remove: vec!["native-label".into()]
                    }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(f.fake.calls()[1].method, HttpMethod::Delete);
    assert!(
        f.fake.calls()[1]
            .target
            .as_str()
            .ends_with("/labels/native-label")
    );
    assert!(f.fake.calls()[1].body.is_empty());
    for add in [true, false] {
        let f = fixture();
        f.json(200, issue(12));
        let mut after = issue(12);
        if !add {
            after["assignees"] = serde_json::json!([]);
        }
        f.json(if add { 201 } else { 200 }, after);
        assert_eq!(
            result(
                f.call(IssueAction::Update {
                    issue: f.reference(12),
                    patch: IssuePatch {
                        assignees: Some(CollectionPatch::Delta {
                            add: if add {
                                vec!["native-user".into()]
                            } else {
                                vec![]
                            },
                            remove: if add {
                                vec![]
                            } else {
                                vec!["native-user".into()]
                            }
                        }),
                        ..Default::default()
                    }
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        assert_eq!(
            payload(&f.fake.calls()[1]),
            serde_json::json!({"assignees":["native-user"]})
        );
        assert_eq!(f.fake.calls().len(), 2);
    }
}
#[tokio::test]
async fn github_unsupported_provider_fields_nondefault_creation_and_multi_write_deltas_fail_before_http()
 {
    let mut create = fields();
    create.status.as_mut().unwrap().name = Some("closed".into());
    let f = fixture();
    assert_eq!(
        result(f.call(IssueAction::Create { fields: create }).await).outcome,
        Outcome::Unsupported
    );
    assert!(f.fake.calls().is_empty());
    for patch in [
        IssuePatch {
            provider_fields: BTreeMap::from([(
                "status".into(),
                FieldPatch::Set(serde_json::json!("In progress")),
            )]),
            ..Default::default()
        },
        IssuePatch {
            labels: Some(CollectionPatch::Delta {
                add: vec!["a".into()],
                remove: vec!["b".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            title: Some("Title".into()),
            labels: Some(CollectionPatch::Delta {
                add: vec!["a".into()],
                remove: vec![],
            }),
            ..Default::default()
        },
    ] {
        let f = fixture();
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
        assert!(f.fake.calls().is_empty());
    }
}
#[tokio::test]
async fn github_permission_conflict_and_throttling_rejections_are_typed_and_credential_echoes_redacted()
 {
    for (status, kind) in [
        (403, ErrorKind::Permission),
        (409, ErrorKind::Conflict),
        (429, ErrorKind::Throttled),
    ] {
        let f = fixture();
        f.json(200, issue(12));
        f.json(
            status,
            serde_json::json!({"message":format!("provider echoed {TOKEN}")}),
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
        assert_eq!(response.error.as_ref().unwrap().kind, kind);
        assert!(!serde_json::to_string(&response).unwrap().contains(TOKEN));
        assert_eq!(f.fake.calls().len(), 2);
    }
}
#[tokio::test]
async fn github_lost_malformed_partial_or_unattributed_mutation_results_remain_uncertain_without_retry()
 {
    for mode in 0..4 {
        let f = fixture();
        match mode {
            0 => f
                .fake
                .push(Script::Error(HttpError::possible(HttpErrorKind::Transport))),
            1 => f.fake.push(Script::json(201, "lost JSON")),
            2 => {
                let mut partial = issue(12);
                partial["labels"] = serde_json::json!([]);
                f.json(201, partial);
            }
            _ => f.json(503, serde_json::json!({"message":"upstream response lost"})),
        }
        assert!(matches!(
            f.call(IssueAction::Create { fields: fields() }).await,
            IssueCallOutcome::Uncertain { .. }
        ));
        assert_eq!(f.fake.calls().len(), 1);
    }
    let f = fixture();
    f.json(200, issue(12));
    f.fake
        .push(Script::Error(HttpError::possible(HttpErrorKind::Transport)));
    assert!(matches!(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                labels: Some(CollectionPatch::Delta {
                    add: vec!["new-label".into()],
                    remove: vec![]
                }),
                ..Default::default()
            }
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 2);
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, serde_json::json!([{"id":123,"name":"native-label"}]));
    f.json(
        404,
        serde_json::json!({"message":"follow-up missing or inaccessible"}),
    );
    assert!(matches!(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                labels: Some(CollectionPatch::Delta {
                    add: vec!["native-label".into()],
                    remove: vec![]
                }),
                ..Default::default()
            }
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 3);
    let f = fixture();
    f.json(200, issue(12));
    f.json(200, issue(13));
    assert!(matches!(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                title: Some("New title".into()),
                ..Default::default()
            }
        })
        .await,
        IssueCallOutcome::Uncertain { .. }
    ));
    assert_eq!(f.fake.calls().len(), 2);
}
