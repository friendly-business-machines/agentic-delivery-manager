#[path = "support/gitea.rs"]
pub mod gitea_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::issues::{gitea::*, http::*, *};
use gitea_fixture::*;
use support::*;
#[test]
fn gitea_schema_evidence_pins_release_124_not_next_or_forgejo_contracts() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/gitea-v1.24.0/source-protocol.json")).unwrap();
    assert_eq!(v["release"], GITEA_RELEASE);
    assert_eq!(v["revision"], GITEA_SOURCE);
    assert_eq!(v["swagger_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(
        v["definitions"]["Issue"]["properties"]["number"]["x-go-name"],
        "Index"
    );
    assert!(v["paths"]["/repos/{owner}/{repo}/issues/{index}/dependencies"].is_object());
    assert!(include_str!("fixtures/gitea-v1.24.0/UPSTREAM-LICENSE").contains("MIT"));
}
#[tokio::test]
async fn gitea_native_repository_index_api_id_labels_and_nullable_pr_metadata_remain_distinct() {
    let f = fixture();
    version(&f);
    f.json(200, issue(12));
    let response = result(
        f.call(IssueAction::Get {
            issue: f.reference(12),
        })
        .await,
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
    assert_eq!(record.labels[0].id, "123");
    assert_eq!(record.assignees[0].name, "native-user");
    assert_eq!(record.provider_data["repository_id"], 42);
    let calls = f.fake.calls();
    assert_eq!(calls[0].target.as_str(), format!("{BASE}/version"));
    assert_eq!(
        calls[1].target.as_str(),
        format!("{BASE}/repos/Owner/Repo/issues/12")
    );
    assert!(
        calls
            .iter()
            .all(|c| c.authentication == HttpAuthentication::Token && c.api_version.is_none())
    );
}
#[tokio::test]
async fn gitea_list_search_and_assignee_filter_use_one_frozen_repository_not_global_owner_search() {
    let f = fixture();
    version(&f);
    terminal(&f, serde_json::json!([issue(12)]));
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some("native & query".into()),
                assignees: vec!["native-user".into()],
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.fake.calls();
    let url = url::Url::parse(calls[1].target.as_str()).unwrap();
    assert_eq!(url.path(), "/root/api/v1/repos/Owner/Repo/issues");
    let q: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(q["type"], "issues");
    assert_eq!(q["q"], "native & query");
    assert_eq!(q["assigned_by"], "native-user");
    assert_eq!(q["limit"], "100");
}
#[tokio::test]
async fn gitea_pr_only_empty_pages_keep_native_next_link_and_foreign_or_changed_cursors_are_not_followed()
 {
    let f = fixture();
    version(&f);
    let mut pr = issue(1);
    pr["pull_request"] = serde_json::json!({"merged":false});
    f.linked(
        serde_json::json!([pr]),
        &format!("<{BASE}/repos/Owner/Repo/issues?type=issues&limit=1&page=2>; rel=\"next\""),
    );
    let ResultData::Issues(first) = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                page: PageRequest {
                    size: 1,
                    continuation: None,
                },
                ..Default::default()
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert!(first.items.is_empty());
    assert_eq!(first.completeness, Completeness::More);
    version(&f);
    terminal(&f, serde_json::json!([issue(2)]));
    let ResultData::Issues(last) = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                page: PageRequest {
                    size: 1,
                    continuation: first.continuation.clone(),
                },
                ..Default::default()
            },
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.completeness, Completeness::Complete);
    version(&f);
    let before = f.fake.calls().len();
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery {
                    text: Some("changed".into()),
                    page: PageRequest {
                        size: 1,
                        continuation: first.continuation
                    },
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
    assert_eq!(f.fake.calls().len(), before + 1);
}
#[tokio::test]
async fn gitea_missing_label_filters_never_silently_broaden_and_ambiguous_published_multi_label_semantics_are_refused()
 {
    let f = fixture();
    version(&f);
    terminal(&f, serde_json::json!([]));
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery {
                    labels: vec!["missing native label".into()],
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 2);
    assert!(
        f.fake
            .calls()
            .iter()
            .all(|c| !c.target.as_str().contains("/issues?"))
    );
    let f = fixture();
    version(&f);
    terminal(&f, serde_json::json!([{"id":123,"name":"Native Label"}]));
    terminal(&f, serde_json::json!([issue(12)]));
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery {
                    labels: vec!["Native Label".into()],
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Succeeded
    );
    let f = fixture();
    version(&f);
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery {
                    labels: vec!["one".into(), "two".into()],
                    ..Default::default()
                }
            })
            .await
        )
        .outcome,
        Outcome::Unsupported
    );
    assert_eq!(f.fake.calls().len(), 1);
}
#[tokio::test]
async fn gitea_metadata_keeps_native_ids_and_incompatible_servers_or_foreign_records_do_not_become_empty_success()
 {
    let f = fixture();
    version(&f);
    terminal(&f, serde_json::json!([{"id":123,"name":"Native Label"}]));
    terminal(&f, serde_json::json!([{"id":456,"login":"native-user"}]));
    let ResultData::Metadata(metadata) = result(
        f.call(IssueAction::Metadata {
            categories: vec![
                MetadataKind::Statuses,
                MetadataKind::Labels,
                MetadataKind::Assignees,
            ],
            page: PageRequest::default(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(
        metadata.categories[&MetadataKind::Statuses].items[0].name,
        "open"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Labels].items[0].id,
        "123"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Assignees].items[0].id,
        "456"
    );
    for version in ["1.25.0", "10.0.0+gitea-1.24.0", "1.24.0-dev"] {
        let f = fixture();
        f.json(200, serde_json::json!({"version":version}));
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
            ErrorKind::UnsupportedVersion
        );
        assert_eq!(f.fake.calls().len(), 1);
    }
    let f = fixture();
    version(&f);
    let mut row = issue(12);
    row["repository"]["name"] = "other".into();
    f.json(200, row);
    assert_eq!(
        result(
            f.call(IssueAction::Get {
                issue: f.reference(12)
            })
            .await
        )
        .outcome,
        Outcome::Failed
    );
    let f = fixture();
    version(&f);
    f.json(
        404,
        serde_json::json!({"message":"missing or inaccessible"}),
    );
    let response = result(
        f.call(IssueAction::Get {
            issue: f.reference(12),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::NotFound);
    assert!(response.error.unwrap().message.contains("inaccessible"));
}
