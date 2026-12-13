#[path = "support/linear.rs"]
pub mod linear_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::issues::{http::*, linear::*, *};
use linear_fixture::*;
use support::*;
fn payload(f: &Fixture, index: usize) -> serde_json::Value {
    serde_json::from_slice(&f.fake.calls()[index].body).unwrap()
}
#[test]
fn linear_protocol_evidence_pins_the_official_schema_digest_and_native_authentication_error_shapes()
{
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/linear-schema/source-protocol.json")).unwrap();
    assert_eq!(v["revision"], LINEAR_SOURCE);
    assert_eq!(v["schema_sha256"], LINEAR_SCHEMA_SHA256);
    let snippets = v["excerpts"].as_array().unwrap();
    assert!(
        snippets.iter().any(|s| s["name"] == "IssueFilter"
            && s["text"].as_str().unwrap().contains("team: TeamFilter"))
    );
    assert!(
        snippets
            .iter()
            .any(|s| s["text"].as_str().unwrap().contains("searchIssues("))
    );
    assert!(
        v["error_types_excerpt"]
            .as_str()
            .unwrap()
            .contains("authentication error")
    );
    assert!(include_str!("fixtures/linear-schema/UPSTREAM-LICENSE").contains("MIT"));
}
#[tokio::test]
async fn linear_native_get_keeps_uuid_display_identifier_team_state_label_and_scalar_user_ids_distinct()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(200, serde_json::json!({"data":{"issue":issue(ISSUE)}}));
    let response = result(
        f.call(IssueAction::Get {
            issue: reference(&f, ISSUE),
        })
        .await,
    );
    let ResultData::Issue(record) = response.data else {
        panic!()
    };
    assert_eq!(
        record.reference.native,
        NativeIssueId::Linear {
            id: ISSUE.into(),
            identifier: Some("ADM-12".into())
        }
    );
    assert_eq!(
        record.status,
        NativeStatus {
            id: Some(STATE.into()),
            name: Some("Needs Context".into())
        }
    );
    assert_eq!(record.labels[0].id, LABEL);
    assert_eq!(record.assignees[0].id, USER);
    assert_eq!(
        f.fake.calls()[0].target.as_str(),
        "https://linear.invalid/graphql"
    );
    assert_eq!(f.fake.calls()[0].method, HttpMethod::Post);
    assert_eq!(payload(&f, 0)["variables"]["id"], ISSUE);
}
#[tokio::test]
async fn linear_list_search_and_filters_are_native_team_scoped_variables_not_interpolated_query_or_task_selection()
 {
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(
        200,
        serde_json::json!({"data":{"issues":page(serde_json::json!([issue(ISSUE)]),false,None)}}),
    );
    let query = IssueQuery {
        statuses: vec![NativeStatus {
            id: Some(STATE.into()),
            name: Some("Needs Context".into()),
        }],
        labels: vec![LABEL.into()],
        assignees: vec![USER.into()],
        ..Default::default()
    };
    let response = result(f.call(IssueAction::List { query }).await);
    assert_eq!(response.outcome, Outcome::Succeeded);
    let body = payload(&f, 0);
    assert_eq!(body["variables"]["filter"]["team"]["id"]["eq"], TEAM);
    assert_eq!(
        body["variables"]["filter"]["or"][0]["state"]["id"]["eq"],
        STATE
    );
    assert_eq!(
        body["variables"]["filter"]["and"][0]["labels"]["some"]["id"]["eq"],
        LABEL
    );
    assert_eq!(
        body["variables"]["filter"]["assignee"]["id"]["in"],
        serde_json::json!([USER])
    );
    let text = "\" } mutation { notInjected }";
    f.json(
        200,
        serde_json::json!({"data":{"searchIssues":page(serde_json::json!([]),false,None)}}),
    );
    let ResultData::Issues(page) = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some(text.into()),
                ..Default::default()
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert!(matches!(page.completeness, Completeness::Incomplete { .. }));
    let body = payload(&f, 1);
    assert_eq!(body["variables"]["term"], text);
    assert_eq!(body["variables"]["team"], TEAM);
    assert_eq!(body["variables"]["filter"]["team"]["id"]["eq"], TEAM);
    assert!(!body["query"].as_str().unwrap().contains(text));
    assert!(body["query"].as_str().unwrap().contains("searchIssues("));
}
#[tokio::test]
async fn linear_cursor_is_native_query_bound_and_missing_or_nonprogressing_cursors_are_not_exhaustion()
 {
    let f = fixture(LinearAuthentication::Bearer);
    f.json(200,serde_json::json!({"data":{"issues":page(serde_json::json!([]),true,Some("native-cursor"))}}));
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery::default(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Empty);
    let ResultData::Issues(page) = response.data else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    f.json(200, serde_json::json!({"data":{"issues":page_value()}}));
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                page: PageRequest {
                    continuation: page.continuation.clone(),
                    ..Default::default()
                },
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    assert_eq!(payload(&f, 1)["variables"]["after"], "native-cursor");
    let before = f.fake.calls().len();
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some("changed query".into()),
                page: PageRequest {
                    continuation: page.continuation,
                    ..Default::default()
                },
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert_eq!(f.fake.calls().len(), before);
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(200,serde_json::json!({"data":{"issues":linear_fixture::page(serde_json::json!([]),true,None)}}));
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery::default()
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
}
fn page_value() -> serde_json::Value {
    page(serde_json::json!([issue(ISSUE)]), false, None)
}
#[tokio::test]
async fn linear_metadata_uses_frozen_team_connections_and_preserves_custom_native_names_and_uuids()
{
    let f = fixture(LinearAuthentication::ApiKey);
    for (field, id, name) in [
        ("states", STATE, "Needs Context"),
        ("labels", LABEL, "Native Label"),
        ("members", USER, "Native User"),
    ] {
        f.json(200,serde_json::json!({"data":{"team":{"id":TEAM,field:page(serde_json::json!([{"id":id,"name":name}]),false,None)}}}));
    }
    let response = result(
        f.call(IssueAction::Metadata {
            categories: vec![
                MetadataKind::Statuses,
                MetadataKind::Labels,
                MetadataKind::Assignees,
            ],
            page: PageRequest::default(),
        })
        .await,
    );
    let ResultData::Metadata(metadata) = response.data else {
        panic!()
    };
    assert_eq!(
        metadata.categories[&MetadataKind::Statuses].items[0],
        MetadataEntry {
            id: STATE.into(),
            name: "Needs Context".into()
        }
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Labels].items[0].id,
        LABEL
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Assignees].items[0].id,
        USER
    );
    for index in 0..3 {
        assert_eq!(payload(&f, index)["variables"]["team"], TEAM);
    }
}
#[tokio::test]
async fn linear_api_key_and_oauth_bearer_are_explicit_native_header_modes_not_harness_login() {
    for (auth, expected) in [
        (LinearAuthentication::ApiKey, HttpAuthentication::ApiKey),
        (LinearAuthentication::Bearer, HttpAuthentication::Bearer),
    ] {
        let f = fixture(auth);
        f.json(200, serde_json::json!({"data":{"issue":issue(ISSUE)}}));
        assert_eq!(
            result(
                f.call(IssueAction::Get {
                    issue: reference(&f, ISSUE)
                })
                .await
            )
            .outcome,
            Outcome::Succeeded
        );
        assert_eq!(f.fake.calls()[0].authentication, expected);
        assert_eq!(f.fake.calls().len(), 1);
    }
}
#[tokio::test]
async fn linear_http_200_native_errors_partial_data_and_foreign_team_results_never_become_empty_success()
 {
    for (native, kind) in [
        ("authentication error", ErrorKind::Authentication),
        ("forbidden", ErrorKind::Permission),
        ("ratelimited", ErrorKind::Throttled),
        ("invalid input", ErrorKind::InvalidInput),
        ("feature not accessible", ErrorKind::Unsupported),
    ] {
        let f = fixture(LinearAuthentication::ApiKey);
        f.json(200,serde_json::json!({"data":null,"errors":[{"message":format!("native echoed {TOKEN}"),"extensions":{"type":native}}]}));
        let response = result(
            f.call(IssueAction::Get {
                issue: reference(&f, ISSUE),
            })
            .await,
        );
        assert_eq!(response.error.as_ref().unwrap().kind, kind);
        assert!(!serde_json::to_string(&response).unwrap().contains(TOKEN));
    }
    let f = fixture(LinearAuthentication::ApiKey);
    f.json(200,serde_json::json!({"data":{"issues":page(serde_json::json!([]),false,None)},"errors":[{"message":"partial data"}]}));
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery::default()
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
    let f = fixture(LinearAuthentication::ApiKey);
    let mut row = issue(ISSUE);
    row["team"]["id"] = "55555555-5555-4555-8555-555555555555".into();
    f.json(200, serde_json::json!({"data":{"issue":row}}));
    assert_eq!(
        result(
            f.call(IssueAction::Get {
                issue: reference(&f, ISSUE)
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
    let f = fixture(LinearAuthentication::ApiKey);
    assert_eq!(
        result(
            f.call(IssueAction::Get {
                issue: reference(&f, "ADM-12")
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
    assert!(f.fake.calls().is_empty());
}
