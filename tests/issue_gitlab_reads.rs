#[path = "support/gitlab.rs"]
pub mod gitlab_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
use agentic_delivery_manager::issues::{gitlab::*, http::fake::*, http::*, *};
use gitlab_fixture::*;
use support::*;
const BASE: &str = "https://gitlab.invalid/root/api/v4";
#[tokio::test]
async fn gitlab_path_is_one_encoded_native_project_selector_and_iid_is_not_global_issue_id() {
    let f = fixture("group/sub/repo", BASE);
    project(&f);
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
    assert_eq!(record.status.name.as_deref(), Some("opened"));
    assert_eq!(record.provider_data["native_project_id"], 42);
    assert_eq!(record.labels[0].id, "native-label");
    assert_eq!(record.assignees[0].id, "456");
    let calls = f.fake.calls();
    assert_eq!(
        calls[0].target.as_str(),
        "https://gitlab.invalid/root/api/v4/projects/group%2Fsub%2Frepo"
    );
    assert_eq!(
        calls[1].target.as_str(),
        "https://gitlab.invalid/root/api/v4/projects/42/issues/12"
    );
    assert!(
        calls.iter().all(
            |c| c.authentication == HttpAuthentication::PrivateToken && c.api_version.is_none()
        )
    );
}
#[tokio::test]
async fn gitlab_native_project_scope_works_for_numeric_hosted_and_namespaced_self_managed_configuration()
 {
    for (selector, base) in [
        ("42", "https://gitlab.com/api/v4"),
        ("group/sub/repo", BASE),
    ] {
        let f = fixture(selector, base);
        project(&f);
        terminal(&f, serde_json::json!([issue(12)]));
        let response = result(
            f.call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        assert!(
            f.fake
                .calls()
                .iter()
                .all(|c| c.target.as_str().starts_with(base))
        );
        let ResultData::Issues(page) = response.data else {
            panic!()
        };
        assert_eq!(page.completeness, Completeness::Complete);
        assert_eq!(
            page.items[0].reference.scope,
            IssueScope::GitlabProject {
                project: selector.into()
            }
        );
    }
}
#[tokio::test]
async fn gitlab_native_filters_use_state_names_label_and_numeric_user_semantics_and_contained_search_data()
 {
    let f = fixture("42", BASE);
    project(&f);
    terminal(&f, serde_json::json!([]));
    let text = "value&state=closed";
    let query = IssueQuery {
        text: Some(text.into()),
        statuses: vec![NativeStatus {
            id: None,
            name: Some("opened".into()),
        }],
        labels: vec!["native-label".into(), "second-label".into()],
        assignees: vec!["456".into()],
        ..Default::default()
    };
    assert_eq!(
        result(f.call(IssueAction::List { query }).await).outcome,
        Outcome::Empty
    );
    let calls = f.fake.calls();
    let url = url::Url::parse(calls[1].target.as_str()).unwrap();
    let pairs: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(pairs["scope"], "all");
    assert_eq!(pairs["issue_type"], "issue");
    assert_eq!(pairs["state"], "opened");
    assert_eq!(pairs["labels"], "native-label,second-label");
    assert_eq!(pairs["assignee_id"], "456");
    assert_eq!(pairs["search"], text);
    for query in [
        IssueQuery {
            statuses: vec![NativeStatus {
                id: None,
                name: Some("open".into()),
            }],
            ..Default::default()
        },
        IssueQuery {
            labels: vec!["None".into()],
            ..Default::default()
        },
        IssueQuery {
            labels: vec!["literal,comma".into()],
            ..Default::default()
        },
        IssueQuery {
            assignees: vec!["native-user".into()],
            ..Default::default()
        },
    ] {
        let f = fixture("42", BASE);
        assert_eq!(
            result(f.call(IssueAction::List { query }).await).outcome,
            Outcome::Unsupported
        );
        assert!(f.fake.calls().is_empty());
    }
}
#[tokio::test]
async fn gitlab_native_next_page_metadata_is_query_bound_and_missing_headers_are_not_false_exhaustion()
 {
    let f = fixture("42", BASE);
    project(&f);
    f.fake.push(Script::Response {
        status: 200,
        headers: vec![("x-next-page".into(), "2".into())],
        body: vec![BodyEvent::Chunk(
            serde_json::json!([issue(12)]).to_string().into_bytes(),
        )],
    });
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
    assert_eq!(first.completeness, Completeness::More);
    project(&f);
    terminal(&f, serde_json::json!([]));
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
    assert_eq!(last.completeness, Completeness::Complete);
    let before = f.fake.calls().len();
    assert_eq!(
        result(
            f.call(IssueAction::List {
                query: IssueQuery {
                    text: Some("other query".into()),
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
    assert_eq!(f.fake.calls().len(), before);
    let f = fixture("42", BASE);
    project(&f);
    f.json(200, serde_json::json!([]));
    let ResultData::Issues(page) = result(
        f.call(IssueAction::List {
            query: IssueQuery::default(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert!(matches!(page.completeness, Completeness::Incomplete { .. }));
}
#[tokio::test]
async fn gitlab_metadata_preserves_native_opened_state_label_ids_names_and_numeric_user_ids() {
    let f = fixture("42", BASE);
    project(&f);
    terminal(&f, serde_json::json!([{"id":123,"name":"native-label"}]));
    terminal(&f, serde_json::json!([{"id":456,"username":"native-user"}]));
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
        metadata.categories[&MetadataKind::Statuses].items[0].name,
        "opened"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Labels].items[0].id,
        "123"
    );
    assert_eq!(
        metadata.categories[&MetadataKind::Assignees].items[0].id,
        "456"
    );
    assert_eq!(f.fake.calls().len(), 3);
}
#[tokio::test]
async fn gitlab_foreign_project_or_issue_ids_and_missing_inaccessible_resources_never_fabricate_empty_success()
 {
    let f = fixture("42", BASE);
    f.json(
        404,
        serde_json::json!({"message":"missing or inaccessible project"}),
    );
    assert_eq!(
        result(
            f.call(IssueAction::Get {
                issue: f.reference(12)
            })
            .await
        )
        .outcome,
        Outcome::NotFound
    );
    assert_eq!(f.fake.calls().len(), 1);
    let f = fixture("42", BASE);
    project(&f);
    let mut row = issue(12);
    row["project_id"] = 43.into();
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
    let f = fixture("42", BASE);
    project(&f);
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
    let f = fixture("other/path", BASE);
    project(&f);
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
    assert_eq!(f.fake.calls().len(), 1);
}
#[test]
fn gitlab_rest_v4_evidence_is_attributed_to_pinned_official_docs_not_an_edition_or_live_account_claim()
 {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/gitlab-rest-v4/source-protocol.json")).unwrap();
    assert_eq!(v["revision"], GITLAB_SOURCE);
    assert_eq!(v["api"], "REST v4");
    assert_eq!(v["license"], "CC-BY-SA-4.0");
    assert!(
        v["excerpts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["text"].as_str().unwrap().contains("/projects/:id/issues"))
    );
    assert!(include_str!("fixtures/gitlab-rest-v4/NOTICE.md").contains("GitLab Inc."));
}
