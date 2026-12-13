#[path = "support/linear.rs"]
pub mod linear_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::{
    issues::{http::fake::*, http::*, *},
    runner::issue_execution::IssueCallOutcome,
};
use linear_fixture::*;
use std::collections::BTreeMap;
use support::*;
fn fields() -> CreateFields {
    CreateFields {
        title: "Native issue".into(),
        description: Some("# Native Markdown\n\nBody.".into()),
        status: Some(NativeStatus {
            id: Some(STATE.into()),
            name: Some("Needs Context".into()),
        }),
        labels: vec![LABEL.into()],
        assignees: vec![USER.into()],
        provider_fields: BTreeMap::new(),
    }
}
fn state(f: &Fixture, id: &str, name: &str) {
    f.json(200,serde_json::json!({"data":{"team":{"id":TEAM,"states":page(serde_json::json!([{"id":id,"name":name}]),false,None)}}}));
}
fn get(f: &Fixture) {
    f.json(200, serde_json::json!({"data":{"issue":issue(ISSUE)}}));
}
fn mutation(f: &Fixture, root: &str, issue: serde_json::Value) {
    f.json(
        200,
        serde_json::json!({"data":{root:{"success":true,"issue":issue}}}),
    );
}
fn input(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice::<serde_json::Value>(&f.fake.calls()[index].body).unwrap()["variables"]["input"].clone()
}
#[tokio::test]
async fn linear_create_requires_its_own_successful_native_mutation_and_exact_team_state_uuid_fields()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    state(&f, STATE, "Needs Context");
    mutation(&f, "issueCreate", issue(ISSUE));
    let response = result(f.call(IssueAction::Create { fields: fields() }).await);
    assert_eq!(response.outcome, Outcome::Succeeded);
    assert_eq!(f.fake.calls().len(), 2);
    assert_eq!(
        input(&f, 1),
        serde_json::json!({"teamId":TEAM,"title":"Native issue","description":"# Native Markdown\n\nBody.","labelIds":[LABEL],"assigneeId":USER,"stateId":STATE,"useDefaultTemplate":false})
    );
    let call: serde_json::Value = serde_json::from_slice(&f.fake.calls()[1].body).unwrap();
    assert!(
        call["query"]
            .as_str()
            .unwrap()
            .contains("issueCreate(input:$input)")
    );
    assert!(call["query"].as_str().unwrap().contains("success issue"));
}
#[tokio::test]
async fn linear_title_only_update_omits_description_assignment_labels_team_moves_and_delegation() {
    let f = fixture(LinearAuthentication::ApiKey);
    get(&f);
    let mut after = issue(ISSUE);
    after["title"] = "Changed".into();
    mutation(&f, "issueUpdate", after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: reference(&f, ISSUE),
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
    assert_eq!(input(&f, 1), serde_json::json!({"title":"Changed"}));
    assert_eq!(f.fake.calls().len(), 2);
}
#[tokio::test]
async fn linear_description_clear_is_empty_string_not_ignored_null_while_scalar_assignee_clear_is_null()
 {
    let f = fixture(LinearAuthentication::Bearer);
    get(&f);
    let mut after = issue(ISSUE);
    after["description"] = "".into();
    after["assignee"] = serde_json::Value::Null;
    after["labels"] = page(serde_json::json!([]), false, None);
    mutation(&f, "issueUpdate", after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: reference(&f, ISSUE),
                patch: IssuePatch {
                    description: FieldPatch::Clear,
                    assignees: Some(CollectionPatch::Set { values: vec![] }),
                    labels: Some(CollectionPatch::Set { values: vec![] }),
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(
        input(&f, 1),
        serde_json::json!({"description":"","assigneeId":null,"labelIds":[]})
    );
    let evidence: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/linear-schema/source-protocol.json")).unwrap();
    let source = evidence["excerpts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "IssueUpdateInput")
        .unwrap()["text"]
        .as_str()
        .unwrap();
    assert!(source.contains("Null also leaves it unchanged"));
}
#[tokio::test]
async fn linear_native_mixed_label_delta_can_share_one_issue_update_without_whole_list_replacement()
{
    let new = "55555555-5555-4555-8555-555555555555";
    let f = fixture(LinearAuthentication::ApiKey);
    get(&f);
    let mut after = issue(ISSUE);
    after["title"] = "Changed".into();
    after["labels"] = page(
        serde_json::json!([{"id":new,"name":"New label","team":null}]),
        false,
        None,
    );
    mutation(&f, "issueUpdate", after);
    assert_eq!(
        result(
            f.call(IssueAction::Update {
                issue: reference(&f, ISSUE),
                patch: IssuePatch {
                    title: Some("Changed".into()),
                    labels: Some(CollectionPatch::Delta {
                        add: vec![new.into()],
                        remove: vec![LABEL.into()]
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
        input(&f, 1),
        serde_json::json!({"title":"Changed","addedLabelIds":[new],"removedLabelIds":[LABEL]})
    );
    assert_eq!(f.fake.calls().len(), 2);
}
#[tokio::test]
async fn linear_transition_resolves_a_native_team_state_without_fixed_lifecycle_or_parent_auto_close_fields()
 {
    let new = "66666666-6666-4666-8666-666666666666";
    let f = fixture(LinearAuthentication::ApiKey);
    get(&f);
    state(&f, new, "Review Ready");
    let mut after = issue(ISSUE);
    after["state"]["id"] = new.into();
    after["state"]["name"] = "Review Ready".into();
    mutation(&f, "issueUpdate", after);
    assert_eq!(
        result(
            f.call(IssueAction::Transition {
                issue: reference(&f, ISSUE),
                status: NativeStatus {
                    id: Some(new.into()),
                    name: Some("Review Ready".into())
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    assert_eq!(input(&f, 2), serde_json::json!({"stateId":new}));
    assert_eq!(f.fake.calls().len(), 3);
}
#[tokio::test]
async fn linear_multi_assignee_scalar_deltas_and_unsupported_fields_fail_before_any_request() {
    let f = fixture(LinearAuthentication::ApiKey);
    let mut create = fields();
    create
        .assignees
        .push("77777777-7777-4777-8777-777777777777".into());
    assert_eq!(
        result(f.call(IssueAction::Create { fields: create }).await).outcome,
        Outcome::Unsupported
    );
    assert!(f.fake.calls().is_empty());
    for patch in [
        IssuePatch {
            assignees: Some(CollectionPatch::Set {
                values: vec![USER.into(), "77777777-7777-4777-8777-777777777777".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            assignees: Some(CollectionPatch::Delta {
                add: vec![USER.into()],
                remove: vec![],
            }),
            ..Default::default()
        },
        IssuePatch {
            provider_fields: BTreeMap::from([(
                "delegateId".into(),
                FieldPatch::Set(serde_json::json!(USER)),
            )]),
            ..Default::default()
        },
    ] {
        let f = fixture(LinearAuthentication::ApiKey);
        assert_eq!(
            result(
                f.call(IssueAction::Update {
                    issue: reference(&f, ISSUE),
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
async fn linear_false_success_missing_issue_partial_errors_and_lost_replies_never_infer_completion_from_matching_fields()
 {
    for mode in 0..5 {
        let f = fixture(LinearAuthentication::ApiKey);
        get(&f);
        match mode {0=>f.json(200,serde_json::json!({"data":{"issueUpdate":{"success":false,"issue":issue(ISSUE)}}})),1=>f.json(200,serde_json::json!({"data":{"issueUpdate":{"success":true}}})),2=>f.json(200,serde_json::json!({"data":{"issueUpdate":{"success":true,"issue":issue(ISSUE)}},"errors":[{"message":"partial native update","extensions":{"type":"invalid input"}}]})),3=>f.json(200,serde_json::json!({"data":null,"errors":[{"message":"native input failure with no transaction evidence","extensions":{"type":"invalid input"}}]})),_=>f.fake.push(Script::Error(HttpError::possible(HttpErrorKind::Transport)))}
        assert!(matches!(
            f.call(IssueAction::Update {
                issue: reference(&f, ISSUE),
                patch: IssuePatch {
                    title: Some("Native issue".into()),
                    ..Default::default()
                }
            })
            .await,
            IssueCallOutcome::Uncertain { .. }
        ));
        assert_eq!(f.fake.calls().len(), 2);
    }
}
#[tokio::test]
async fn linear_ambiguous_native_state_names_do_not_choose_the_first_state_or_send_a_mutation() {
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(200,serde_json::json!({"data":{"team":{"id":TEAM,"states":page(serde_json::json!([{"id":STATE,"name":"Needs Context"},{"id":"77777777-7777-4777-8777-777777777777","name":"Needs Context"}]),false,None)}}}));
    let mut create = fields();
    create.status.as_mut().unwrap().id = None;
    assert_eq!(
        result(f.call(IssueAction::Create { fields: create }).await).outcome,
        Outcome::Conflict
    );
    assert_eq!(f.fake.calls().len(), 1);
}
