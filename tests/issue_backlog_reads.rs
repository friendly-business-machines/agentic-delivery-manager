#[path = "support/backlog.rs"]
mod backlog;
use agentic_delivery_manager::issues::{process::fake::Script, *};
use backlog::*;
#[tokio::test]
async fn missing_native_tracker_executable_is_an_infrastructure_failure_not_an_empty_query_or_setup_attempt()
 {
    let f = Fixture::new(SAFE_CONFIG);
    let mut missing = Script::output("");
    missing.launch_error = Some(
        agentic_delivery_manager::issues::process::ProcessError::not_started(
            agentic_delivery_manager::issues::process::ProcessErrorKind::ExecutableMissing,
        ),
    );
    f.scope.push(missing);
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery::default(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert_eq!(response.error.unwrap().kind, ErrorKind::Transport);
    assert!(matches!(response.data, ResultData::None));
    assert_eq!(f.scope.calls().len(), 1);
    assert_eq!(f.scope.calls()[0].args, ["--version"]);
}
#[tokio::test]
async fn pinned_backlog_list_search_get_preserve_native_states_text_and_direct_not_derived_dependencies()
 {
    let f = Fixture::new(SAFE_CONFIG);
    f.script(&list(vec![task("task-1")]));
    let text = "--status=Done; $(touch outside)";
    let result = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some(text.into()),
                statuses: vec![NativeStatus {
                    id: None,
                    name: Some("Review Needed".into()),
                }],
                labels: vec!["bug".into(), "docs".into()],
                assignees: vec!["@reader".into()],
                parent: Some(f.reference("task-3")),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(result.outcome, Outcome::Succeeded);
    let ResultData::Issues(page) = result.data else {
        panic!()
    };
    assert_eq!(page.items[0].status.name.as_deref(), Some("Review Needed"));
    assert_eq!(
        page.items[0].provider_data["direct_dependencies"],
        serde_json::json!(["task-2"])
    );
    assert!(!serde_json::to_string(&page).unwrap().contains("task-99"));
    assert!(page.items[0].description.is_none());
    assert_eq!(page.items[0].provider_data["description_available"], false);
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].args, vec!["--version"]);
    assert!(calls[1].args.contains(&format!("--search={text}")));
    assert!(calls[1].args.contains(&"--labels=bug,docs".into()));
    assert!(calls[1].args.contains(&"--parent=task-3".into()));
    assert_eq!(calls[1].program, "explicit-backlog");
    assert!(calls[1].stdin_closed);
    f.script(&view(task("task-1")));
    let result = backlog::result(
        f.call(IssueAction::Get {
            issue: f.reference("task-1"),
        })
        .await,
    );
    let ResultData::Issue(issue) = result.data else {
        panic!()
    };
    assert_eq!(
        issue.description.as_deref(),
        Some("Exact **Markdown**\n\nKeep it.")
    );
    assert_eq!(issue.reference.scope, f.connection.scope().unwrap());
}
#[tokio::test]
async fn backlog_window_cursors_bind_filters_and_preserve_more_versus_complete() {
    let f = Fixture::new(SAFE_CONFIG);
    let mut first: serde_json::Value = serde_json::from_str(&list(vec![task("task-1")])).unwrap();
    first["total"] = 2.into();
    first["nextSkip"] = 1.into();
    f.script(&first.to_string());
    let query = IssueQuery {
        page: PageRequest {
            size: 1,
            continuation: None,
        },
        ..Default::default()
    };
    let ResultData::Issues(page) = result(
        f.call(IssueAction::List {
            query: query.clone(),
        })
        .await,
    )
    .data
    else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::More);
    let continuation = page.continuation.unwrap();
    let mut second: serde_json::Value = serde_json::from_str(&list(vec![task("task-2")])).unwrap();
    second["total"] = 2.into();
    second["nextSkip"] = serde_json::Value::Null;
    f.script(&second.to_string());
    let mut next = query.clone();
    next.page.continuation = Some(continuation.clone());
    let ResultData::Issues(page) = result(f.call(IssueAction::List { query: next }).await).data
    else {
        panic!()
    };
    assert_eq!(page.completeness, Completeness::Complete);
    assert!(f.scope.calls()[3].args.contains(&"--skip=1".into()));
    f.scope.push(Script::output("1.57.4"));
    let mut foreign = query;
    foreign.text = Some("changed".into());
    foreign.page.continuation = Some(continuation);
    let error = result(f.call(IssueAction::List { query: foreign }).await);
    assert_eq!(error.error.unwrap().kind, ErrorKind::InvalidInput);
    assert_eq!(f.scope.calls().len(), 5);
}
#[tokio::test]
async fn backlog_metadata_comes_from_native_configuration_without_inventing_an_assignee_roster() {
    let f = Fixture::new(SAFE_CONFIG);
    f.scope.push(Script::output("1.57.4"));
    let result = result(
        f.call(IssueAction::Metadata {
            categories: vec![
                MetadataKind::Statuses,
                MetadataKind::Labels,
                MetadataKind::Assignees,
            ],
            page: PageRequest {
                size: 1,
                continuation: None,
            },
        })
        .await,
    );
    let ResultData::Metadata(data) = result.data else {
        panic!()
    };
    assert_eq!(
        data.categories[&MetadataKind::Statuses].items[0].name,
        "To Do"
    );
    assert_eq!(
        data.categories[&MetadataKind::Statuses].completeness,
        Completeness::More
    );
    assert!(data.unavailable[&MetadataKind::Assignees].contains("not a roster"));
    assert_eq!(f.scope.calls().len(), 1);
    f.scope.push(Script::output("1.57.4"));
    let ResultData::Capabilities(capabilities) =
        backlog::result(f.call(IssueAction::Capabilities).await).data
    else {
        panic!()
    };
    assert!(capabilities.operations[&Operation::Get].implemented);
    assert!(capabilities.filters["text"].implemented);
    assert!(capabilities.operations[&Operation::Create].implemented);
    assert!(!capabilities.fields[&Operation::Transition]["status.id"].implemented);
}
#[tokio::test]
async fn unsafe_or_migration_needing_backlog_configuration_is_refused_before_any_native_command() {
    for config in [
        SAFE_CONFIG.replace("auto_commit: false", "auto_commit: true"),
        SAFE_CONFIG.replace("remote_operations: false", "remote_operations: true"),
        SAFE_CONFIG.replace("task_prefix: task\n", ""),
        SAFE_CONFIG.replace("default_port: 6420\n", ""),
        SAFE_CONFIG.replace("auto_open_browser: false\n", ""),
        format!("{SAFE_CONFIG}milestones: [legacy]\n"),
        format!("{SAFE_CONFIG}auto_commit: true\n"),
        SAFE_CONFIG.replace("remote_operations:", "\"remote_operations\":"),
        format!("{SAFE_CONFIG}on_status_change: arbitrary-shell-hook\n"),
        format!("{SAFE_CONFIG}on_status_change: null\n"),
        format!("{SAFE_CONFIG}onStatusChange: {{command: unsafe}}\n"),
    ] {
        let f = Fixture::new(&config);
        let error = result(
            f.call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await,
        );
        assert_eq!(error.error.unwrap().kind, ErrorKind::InvalidInput);
        assert!(f.scope.calls().is_empty());
        assert_eq!(
            std::fs::read_to_string(f.root.path().join("tracker/backlog/config.yml")).unwrap(),
            config
        );
    }
}
#[tokio::test]
async fn root_hidden_and_custom_backlog_layouts_resolve_only_inside_the_selected_existing_project()
{
    for (directory, root_config) in [
        (".backlog", false),
        ("custom/tasks-store", true),
        ("backlog", true),
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        if directory != "backlog" {
            std::fs::create_dir_all(f.root.path().join("tracker").join(directory)).unwrap();
            std::fs::rename(
                f.root.path().join("tracker/backlog/config.yml"),
                f.root
                    .path()
                    .join("tracker")
                    .join(directory)
                    .join("config.yml"),
            )
            .unwrap();
        }
        if root_config {
            std::fs::write(
                f.root.path().join("tracker/backlog.config.yml"),
                format!("{SAFE_CONFIG}backlog_directory: {directory}\n"),
            )
            .unwrap();
        }
        f.script(&list(vec![]));
        let response = result(
            f.call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Empty);
        assert_eq!(f.scope.calls().len(), 2);
    }
    let f = Fixture::new(SAFE_CONFIG);
    std::fs::remove_file(f.root.path().join("tracker/backlog/config.yml")).unwrap();
    std::fs::create_dir_all(f.root.path().join("backlog")).unwrap();
    std::fs::write(f.root.path().join("backlog/config.yml"), SAFE_CONFIG).unwrap();
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery::default(),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert!(f.scope.calls().is_empty());
}
#[tokio::test]
async fn native_backlog_envelope_and_required_data_failures_never_become_empty_success() {
    for body in [
        "{}".into(),
        "{\"schemaVersion\":2,\"kind\":\"task-list\",\"tasks\":[]}".into(),
        "{\"schemaVersion\":1,\"kind\":\"task-list\"}".into(),
        "{\"schemaVersion\":1,\"kind\":\"search\",\"tasks\":[]}".into(),
        "{\"schemaVersion\":1,\"schemaVersion\":1,\"tasks\":[]}".into(),
        list(vec![serde_json::json!({"id":"task-1","title":"partial"})]),
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        f.script(&body);
        let response = result(
            f.call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(matches!(response.data, ResultData::None));
    }
    let f = Fixture::new(SAFE_CONFIG);
    f.scope
        .push(Script::output("a newer unknown Backlog release"));
    let response = result(
        f.call(IssueAction::Get {
            issue: f.reference("task-1"),
        })
        .await,
    );
    assert_eq!(response.error.unwrap().kind, ErrorKind::UnsupportedVersion);
    assert_eq!(f.scope.calls().len(), 1);
}
#[tokio::test]
async fn backlog_filters_that_cannot_be_represented_exactly_are_not_silently_dropped() {
    for query in [
        IssueQuery {
            assignees: vec!["one".into(), "two".into()],
            ..Default::default()
        },
        IssueQuery {
            labels: vec!["one,two".into()],
            ..Default::default()
        },
        IssueQuery {
            statuses: vec![NativeStatus {
                id: Some("invented-uuid".into()),
                name: Some("Review Needed".into()),
            }],
            ..Default::default()
        },
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        f.scope.push(Script::output("1.57.4"));
        let response = result(f.call(IssueAction::List { query }).await);
        assert_eq!(response.outcome, Outcome::Unsupported);
        assert_eq!(f.scope.calls().len(), 1);
    }
}
#[cfg(unix)]
#[tokio::test]
async fn native_preflight_refuses_symlink_configuration_without_running_a_tool_or_rewriting_settings()
 {
    let f = Fixture::new(SAFE_CONFIG);
    let path = f.root.path().join("tracker/backlog/config.yml");
    std::fs::remove_file(&path).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("unsafe.yml"),
        SAFE_CONFIG.replace("auto_commit: false", "auto_commit: true"),
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.path().join("unsafe.yml"), path).unwrap();
    let response = result(f.call(IssueAction::Capabilities).await);
    assert_eq!(response.outcome, Outcome::Failed);
    assert!(f.scope.calls().is_empty());
}
#[tokio::test]
async fn task_only_root_search_uses_its_versioned_envelope_and_terminal_option_safe_text() {
    let f = Fixture::new(SAFE_CONFIG);
    let text = "--status=Done; $(touch outside)\nmarkdown";
    f.script(&serde_json::json!({"schemaVersion":1,"kind":"search","results":[{"type":"task","data":task("task-1")}]}).to_string());
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some(text.into()),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.scope.calls();
    assert_eq!(calls[1].args[0], "search");
    assert!(calls[1].args.contains(&"--type=task".into()));
    assert_eq!(&calls[1].args[calls[1].args.len() - 2..], ["--", text]);
    f.script(&serde_json::json!({"schemaVersion":1,"kind":"search","results":[{"type":"document","data":{"id":"doc-1"}}]}).to_string());
    let response = result(
        f.call(IssueAction::List {
            query: IssueQuery {
                text: Some("text".into()),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert!(matches!(response.data, ResultData::None));
}
#[test]
fn backlog_source_protocol_provenance_is_immutable_and_includes_native_startup_migration_hazards() {
    let manifest: serde_json::Value = serde_json::from_slice(include_bytes!(
        "fixtures/backlog-v1.57.4/source-protocol.json"
    ))
    .unwrap();
    assert_eq!(
        manifest["revision"],
        agentic_delivery_manager::issues::backlog::BACKLOG_SOURCE
    );
    assert_eq!(manifest["tag"], "v1.57.4");
    let sources = manifest["upstream_sources"].as_array().unwrap();
    assert!(sources.iter().all(|s| {
        s["url"]
            .as_str()
            .unwrap()
            .contains(agentic_delivery_manager::issues::backlog::BACKLOG_SOURCE)
            && s["sha256"].as_str().unwrap().len() == 64
    }));
    let excerpts = manifest["excerpts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["text"].as_str().unwrap())
        .collect::<String>();
    for contract in [
        "ensureConfigMigrated",
        "needsDraftPrefixMigration",
        "task_prefix",
        "schemaVersion: 1",
        "dependencyGraph",
        "nextSkip",
        "autoCommit",
        "remoteOperations",
    ] {
        assert!(excerpts.contains(contract), "{contract}");
    }
}
