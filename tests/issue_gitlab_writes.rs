#[path = "support/gitlab.rs"]
pub mod gitlab_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use gitlab_fixture::*;
use std::collections::BTreeMap;
use support::*;
const BASE: &str = "https://gitlab.invalid/root/api/v4";
fn fields() -> CreateFields {
    CreateFields {
        title: "Native issue".into(),
        description: Some("# Native Markdown\n\nBody.".into()),
        status: Some(NativeStatus {
            id: None,
            name: Some("opened".into()),
        }),
        labels: vec!["native-label".into()],
        assignees: vec!["456".into()],
        provider_fields: BTreeMap::new(),
    }
}
fn body(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice(&f.fake.calls()[index].body).unwrap()
}
fn before(f: &Fixture) {
    project(f);
    f.json(200, issue(12));
}
const QUICK_ACTION_DESCRIPTIONS: &[&str] = &[
    "Review\n/close",
    "/assign @person",
    "\r/label ~security",
    "Review\n/c\rlos\re",
    "    /assign @person",
    "```\n/close\n```",
    "Review\n/shrug",
    "/CLOSE",
];
#[tokio::test]
async fn gitlab_create_description_quick_actions_reject_before_http_without_partial_field_writes() {
    for text in QUICK_ACTION_DESCRIPTIONS {
        let f = fixture("42", BASE);
        let mut create = fields();
        create.description = Some((*text).into());
        let response = result(f.call(IssueAction::Create { fields: create }).await);
        assert_eq!(response.outcome, Outcome::Failed);
        assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
        assert!(
            f.fake.calls().is_empty(),
            "quick-action description must never reach HTTP"
        );
    }
}
#[tokio::test]
async fn gitlab_update_description_quick_actions_reject_before_http_without_partial_field_writes() {
    for text in QUICK_ACTION_DESCRIPTIONS {
        let f = fixture("42", BASE);
        let response = result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    title: Some("Must not be applied".into()),
                    description: FieldPatch::Set((*text).into()),
                    labels: Some(CollectionPatch::Set {
                        values: vec!["must-not-be-applied".into()],
                    }),
                    ..Default::default()
                },
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Failed);
        assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
        assert!(
            f.fake.calls().is_empty(),
            "quick-action description must never reach HTTP"
        );
    }
}
#[tokio::test]
async fn gitlab_safe_literal_descriptions_are_not_escaped_or_rewritten_for_create_or_update() {
    let text = "Use `/close` in prose.\n\n    print('literal')\n\nParagraph with /assign inside.";
    for create in [true, false] {
        let f = fixture("42", BASE);
        if create {
            project(&f);
        } else {
            before(&f);
        }
        let mut after = issue(12);
        after["description"] = text.into();
        f.json(if create { 201 } else { 200 }, after);
        let action = if create {
            let mut fields = fields();
            fields.description = Some(text.into());
            IssueAction::Create { fields }
        } else {
            IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    description: FieldPatch::Set(text.into()),
                    ..Default::default()
                },
            }
        };
        let response = result(f.call(action).await);
        assert_eq!(response.outcome, Outcome::Succeeded);
        let ResultData::Issue(record) = response.data else {
            panic!("native issue result required")
        };
        assert_eq!(record.description.as_deref(), Some(text));
        let calls = f.fake.calls();
        let writes: Vec<_> = calls
            .iter()
            .filter(|c| c.method != HttpMethod::Get)
            .collect();
        assert_eq!(writes.len(), 1);
        let sent: serde_json::Value = serde_json::from_slice(&writes[0].body).unwrap();
        assert_eq!(sent["description"], text);
        assert!(sent.get("state_event").is_none());
    }
}
#[tokio::test]
async fn gitlab_create_is_one_native_post_with_explicit_project_issue_type_labels_and_numeric_user_ids()
 {
    let f = fixture("group/sub/repo", BASE);
    project(&f);
    f.json(201, issue(12));
    assert_eq!(
        result(f.call(IssueAction::Create { fields: fields() }).await).outcome,
        Outcome::Succeeded
    );
    let calls = f.fake.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].method, HttpMethod::Post);
    assert!(calls[1].target.as_str().ends_with("/projects/42/issues"));
    assert_eq!(
        body(&f, 1),
        serde_json::json!({"title":"Native issue","description":"# Native Markdown\n\nBody.","issue_type":"issue","labels":"native-label","assignee_ids":[456]})
    );
    assert!(body(&f, 1).get("state_event").is_none());
}
#[tokio::test]
async fn gitlab_title_only_put_preserves_omitted_fields_and_clear_replace_have_native_empty_values()
{
    let f = fixture("42", BASE);
    before(&f);
    let mut after = issue(12);
    after["title"] = "Changed".into();
    f.json(200, after);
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
    assert_eq!(f.fake.calls()[2].method, HttpMethod::Put);
    assert_eq!(body(&f, 2), serde_json::json!({"title":"Changed"}));
    let f = fixture("42", BASE);
    before(&f);
    let mut after = issue(12);
    after["description"] = "".into();
    after["labels"] = serde_json::json!([]);
    after["assignees"] = serde_json::json!([]);
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    description: FieldPatch::Clear,
                    labels: Some(CollectionPatch::Set { values: vec![] }),
                    assignees: Some(CollectionPatch::Set { values: vec![] }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(
        body(&f, 2),
        serde_json::json!({"description":"","labels":"","assignee_ids":[]})
    );
}
#[tokio::test]
async fn gitlab_mixed_label_delta_and_other_fields_share_one_native_put_without_whole_list_replacement()
 {
    let f = fixture("42", BASE);
    before(&f);
    let mut after = issue(12);
    after["title"] = "Changed".into();
    after["labels"] = serde_json::json!(["new-label"]);
    f.json(200, after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: f.reference(12),
                patch: IssuePatch {
                    title: Some("Changed".into()),
                    labels: Some(CollectionPatch::Delta {
                        add: vec!["new-label".into()],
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
    assert_eq!(
        body(&f, 2),
        serde_json::json!({"title":"Changed","add_labels":"new-label","remove_labels":"native-label"})
    );
    assert_eq!(f.fake.calls().len(), 3);
}
#[tokio::test]
async fn gitlab_explicit_native_closed_and_opened_use_close_reopen_events_never_status_labels() {
    for (state, event) in [("closed", "close"), ("opened", "reopen")] {
        let f = fixture("42", BASE);
        before(&f);
        let mut after = issue(12);
        after["state"] = state.into();
        f.json(200, after);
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
        assert_eq!(body(&f, 2), serde_json::json!({"state_event":event}));
        assert_eq!(f.fake.calls().len(), 3);
    }
}
#[tokio::test]
async fn gitlab_unsupported_native_fields_comma_labels_and_incremental_assignees_fail_before_http()
{
    for patch in [
        IssuePatch {
            provider_fields: BTreeMap::from([(
                "workflow_state".into(),
                FieldPatch::Set(serde_json::json!("Done")),
            )]),
            ..Default::default()
        },
        IssuePatch {
            labels: Some(CollectionPatch::Set {
                values: vec!["literal,comma".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            assignees: Some(CollectionPatch::Delta {
                add: vec!["456".into()],
                remove: vec![],
            }),
            ..Default::default()
        },
    ] {
        let f = fixture("42", BASE);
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
    let f = fixture("42", BASE);
    let mut create = fields();
    create.status.as_mut().unwrap().name = Some("closed".into());
    assert_eq!(
        result(f.call(IssueAction::Create { fields: create }).await).outcome,
        Outcome::Unsupported
    );
    assert!(f.fake.calls().is_empty());
}
#[tokio::test]
async fn gitlab_permission_validation_and_rate_limit_failures_are_typed_and_credential_echoes_are_redacted()
 {
    let f = fixture("42", BASE);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference(12),
            patch: IssuePatch {
                assignees: Some(CollectionPatch::Set {
                    values: vec!["not-a-native-numeric-id".into()],
                }),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.error.unwrap().kind, ErrorKind::InvalidInput);
    assert!(f.fake.calls().is_empty());
    for (status, kind) in [(403, ErrorKind::Permission), (429, ErrorKind::Throttled)] {
        let f = fixture("42", BASE);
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
        assert_eq!(response.error.as_ref().unwrap().kind, kind);
        assert!(!serde_json::to_string(&response).unwrap().contains(TOKEN));
        assert_eq!(f.fake.calls().len(), 3);
    }
}
#[tokio::test]
async fn gitlab_partial_native_conflicts_or_lost_mutation_results_require_reconciliation_not_replay()
 {
    for mode in 0..4 {
        let f = fixture("42", BASE);
        before(&f);
        match mode {0=>f.json(409,serde_json::json!({"message":"title conflict; label or state fields may already be applied"})),1=>f.fake.push(Script::Error(HttpError::possible(HttpErrorKind::Transport))),2=>f.json(400,serde_json::json!({"message":"native validation error without rollback evidence"})),_=>f.fake.push(Script::json(200,"lost JSON"))}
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
    let evidence: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/gitlab-rest-v4/source-protocol.json")).unwrap();
    assert!(evidence["excerpts"].as_array().unwrap().iter().any(|e| {
        e["text"]
            .as_str()
            .unwrap()
            .contains("Label and state changes in the same request might already be applied")
    }));
}
