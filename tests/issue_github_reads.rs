#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::issues::{github::*, http::fake::*, http::*, *};
use support::*;
#[path = "support/github.rs"]
pub mod github_fixture;
use github_fixture::*;
#[test]
fn github_protocol_evidence_is_the_exact_versioned_official_schema_not_latest_or_live_compatibility()
 {
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/github-2026-03-10/source-protocol.json"
    ))
    .unwrap();
    assert_eq!(v["api_version"], GITHUB_API_VERSION);
    assert_eq!(v["revision"], GITHUB_SOURCE);
    assert_eq!(
        v["source_path"],
        "descriptions/api.github.com/api.github.com.2026-03-10.json"
    );
    assert_eq!(v["source_sha256"].as_str().unwrap().len(), 64);
    let description = v["paths"]["/repos/{owner}/{repo}/issues"]["get"]["description"]
        .as_str()
        .unwrap();
    assert!(description.contains("pull_request"));
    assert!(
        v["paths"]["/repos/{owner}/{repo}/issues/{issue_number}/dependencies/blocked_by"]
            .is_object()
    );
    assert!(include_str!("fixtures/github-2026-03-10/UPSTREAM-LICENSE").contains("MIT"));
}
#[tokio::test]
async fn github_scoped_reads_keep_repository_numbers_api_ids_native_labels_and_users_distinct() {
    let f = fixture();
    let mut native = issue(12);
    native["status"] = serde_json::json!({"id":4,"name":"In progress","category":"started"});
    f.json(200, native);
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
    assert_eq!(record.status.name.as_deref(), Some("open"));
    assert_eq!(
        record.provider_data["planning_status"],
        serde_json::json!({"id":4,"name":"In progress","category":"started"})
    );
    assert_eq!(
        record.description.as_deref(),
        Some("# Native Markdown\n\nBody.")
    );
    assert_eq!(
        record.labels[0],
        MetadataEntry {
            id: "123".into(),
            name: "native-label".into()
        }
    );
    assert_eq!(
        record.assignees[0],
        MetadataEntry {
            id: "456".into(),
            name: "native-user".into()
        }
    );
    let call = &f.fake.calls()[0];
    assert_eq!(call.method, HttpMethod::Get);
    assert_eq!(
        call.target.as_str(),
        "https://github.invalid/api/v3/repos/Owner/Repo/issues/12"
    );
    assert_eq!(call.api_version.as_deref(), Some(GITHUB_API_VERSION));
    assert_eq!(call.authentication, HttpAuthentication::Bearer);
}
#[tokio::test]
async fn github_pr_only_pages_are_empty_but_not_exhausted_and_link_continuations_keep_scope_and_filters()
 {
    let f = fixture();
    let mut pr = issue(1);
    pr["pull_request"] =
        serde_json::json!({"url":"https://github.invalid/api/v3/repos/owner/repo/pulls/1"});
    f.linked(serde_json::json!([pr]),"<https://github.invalid/api/v3/repos/Owner/Repo/issues?per_page=1&page=2>; rel=\"next\", <https://github.invalid/api/v3/repos/Owner/Repo/issues?per_page=1&page=3>; rel=\"last\"");
    let query = IssueQuery {
        page: PageRequest {
            size: 1,
            continuation: None,
        },
        ..Default::default()
    };
    let response = result(
        f.call(IssueAction::List {
            query: query.clone(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Empty);
    let ResultData::Issues(page) = response.data else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    f.json(200, serde_json::json!([issue(2)]));
    let mut next = query;
    next.page.continuation = page.continuation;
    let ResultData::Issues(page) = result(f.call(IssueAction::List { query: next }).await).data
    else {
        panic!()
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.completeness, Completeness::Complete);
    assert!(f.fake.calls()[1].target.as_str().contains("page=2"));
}
#[tokio::test]
async fn github_rejects_foreign_or_filter_changing_next_links_and_foreign_query_cursors() {
    for href in [
        "https://foreign.invalid/api/v3/repos/Owner/Repo/issues?per_page=1&page=2",
        "https://github.invalid/api/v3/repos/other/repo/issues?per_page=1&page=2",
        "https://github.invalid/api/v3/repos/Owner/Repo/issues?per_page=1&page=2&state=closed",
    ] {
        let f = fixture();
        f.linked(
            serde_json::json!([issue(1)]),
            &format!("<{href}>; rel=\"next\""),
        );
        let response = result(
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
        );
        assert_eq!(response.outcome, Outcome::Failed);
        assert_eq!(f.fake.calls().len(), 1);
    }
    let f = fixture();
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                page: PageRequest {
                    size: 1,
                    continuation: Some(Continuation {
                        opaque: "{\"version\":1,\"page\":2}".into(),
                        query_fingerprint: "foreign".into(),
                    }),
                },
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert!(f.fake.calls().is_empty());
}
#[tokio::test]
async fn github_search_qualifies_issue_repository_and_native_literal_terms_with_explicit_incompleteness()
 {
    let f = fixture();
    f.json(
        200,
        serde_json::json!({"total_count":1001,"incomplete_results":false,"items":[issue(12)]}),
    );
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some("repo:other/private is:pr".into()),
                labels: vec!["native-label".into()],
                assignees: vec!["native-user".into()],
                ..Default::default()
            },
        })
        .await,
    );
    let ResultData::Issues(page) = response.data else {
        panic!()
    };
    assert!(matches!(page.completeness, Completeness::Incomplete { .. }));
    let calls = f.fake.calls();
    let url = url::Url::parse(calls[0].target.as_str()).unwrap();
    assert_eq!(url.path(), "/api/v3/search/issues");
    let query = url.query_pairs().find(|(k, _)| k == "q").unwrap().1;
    assert_eq!(
        query,
        "repo:Owner/Repo is:issue \"repo:other/private is:pr\" label:\"native-label\" assignee:native-user"
    );
}
#[tokio::test]
async fn github_filter_validation_never_turns_unknown_state_ids_csv_labels_or_wildcard_assignees_into_other_queries()
 {
    for query in [
        IssueQuery {
            statuses: vec![NativeStatus {
                id: Some("closed".into()),
                name: None,
            }],
            ..Default::default()
        },
        IssueQuery {
            labels: vec!["literal,comma".into()],
            ..Default::default()
        },
        IssueQuery {
            assignees: vec!["none".into()],
            ..Default::default()
        },
        IssueQuery {
            assignees: vec!["one".into(), "two".into()],
            ..Default::default()
        },
    ] {
        let f = fixture();
        let response = result(f.call(IssueAction::List { query }).await);
        assert_eq!(response.outcome, Outcome::Unsupported);
        assert!(f.fake.calls().is_empty());
    }
}
#[tokio::test]
async fn github_metadata_keeps_native_state_names_label_api_ids_and_user_logins_without_auth_setup()
{
    let f = fixture();
    f.json(200, serde_json::json!([{"id":123,"name":"native-label"}]));
    f.json(200, serde_json::json!([{"id":456,"login":"native-user"}]));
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
        metadata.categories[&MetadataKind::Statuses].items[1].name,
        "closed"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Labels].items[0].id,
        "123"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Assignees].items[0].name,
        "native-user"
    );
    assert_eq!(f.fake.calls().len(), 2);
}
#[tokio::test]
async fn github_missing_inaccessible_malformed_foreign_and_pr_targets_are_never_false_empty_success()
 {
    let f = fixture();
    f.json(404, serde_json::json!({"message":"Not Found"}));
    let response = result(
        f.call(IssueAction::Get {
            issue: f.reference(12),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::NotFound);
    assert!(response.error.unwrap().message.contains("inaccessible"));
    let mut foreign = issue(12);
    foreign["repository_url"] = "https://github.invalid/api/v3/repos/other/private".into();
    let mut pr = issue(12);
    pr["pull_request"] = serde_json::json!({});
    for row in [serde_json::json!({}), foreign, pr] {
        let f = fixture();
        f.json(200, row);
        let response = result(
            f.call(IssueAction::Get {
                issue: f.reference(12),
            })
            .await,
        );
        assert!(!matches!(
            response.outcome,
            Outcome::Succeeded | Outcome::Empty
        ));
    }
    let f = fixture();
    f.fake.push(Script::json(200, "{\"id\":1,\"id\":2}"));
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
    f.json(200, issue(12));
    let mut reference = f.reference(12);
    reference.native = NativeIssueId::Number {
        number: 12,
        api_id: Some("9999".into()),
    };
    assert_eq!(
        result(f.call(IssueAction::Get { issue: reference }).await).outcome,
        Outcome::Failed
    );
}
