#[path = "support/backlog.rs"]
mod backlog;
use agentic_delivery_manager::issues::{
    process::{fake::*, *},
    *,
};
pub use backlog::*;
fn fields() -> CreateFields {
    CreateFields {
        title: "new task".into(),
        description: None,
        status: None,
        labels: vec![],
        assignees: vec![],
        provider_fields: Default::default(),
    }
}
fn plain(id: &str, title: &str) -> String {
    format!(
        "File: /selected/tracker/backlog/tasks/{id} - title.md\n\nTask {id} - {title}\n{}\n\nStatus: Review Needed\n",
        "=".repeat(50)
    )
}
fn push_edit(f: &Fixture, before: serde_json::Value, after: serde_json::Value) {
    f.scope.push(Script::output("1.57.4"));
    f.scope.push(Script::output(view(before)));
    f.scope.push(Script::output(plain(
        after["id"].as_str().unwrap(),
        after["title"].as_str().unwrap(),
    )));
    f.scope.push(Script::output(view(after)));
}
#[tokio::test]
async fn backlog_create_uses_one_literal_argv_mutation_pinned_plain_id_and_one_json_verification() {
    let f = Fixture::new(SAFE_CONFIG);
    let title = "--status=Done; $(touch outside)\nMarkdown title";
    let body = "Exact **Markdown**\n\n- First\n- Second";
    let mut native = task("TASK-12");
    native["title"] = title.into();
    native["description"] = body.into();
    native["assignees"] = serde_json::json!(["@one", "@two"]);
    native["labels"] = serde_json::json!(["bug", "docs"]);
    f.scope.push(Script::output("1.57.4"));
    f.scope.push(Script::output(plain("TASK-12", title)));
    f.scope.push(Script::output(view(native)));
    let response = result(
        f.call(IssueAction::Create {
            fields: CreateFields {
                title: title.into(),
                description: Some(body.into()),
                status: Some(NativeStatus {
                    id: None,
                    name: Some("Review Needed".into()),
                }),
                labels: vec!["bug".into(), "docs".into()],
                assignees: vec!["@one".into(), "@two".into()],
                provider_fields: Default::default(),
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Issue(issue) = response.data else {
        panic!()
    };
    assert_eq!(issue.title, title);
    assert_eq!(issue.description.as_deref(), Some(body));
    assert_eq!(
        issue.reference.native,
        NativeIssueId::Local {
            id: "TASK-12".into()
        }
    );
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(&calls[1].args[..2], ["task", "create"]);
    assert!(calls[1].args.contains(&"--plain".into()));
    assert_eq!(&calls[1].args[calls[1].args.len() - 2..], ["--", title]);
    assert!(calls[1].args.contains(&format!("--description={body}")));
    assert!(calls[1].args.contains(&"--labels=bug,docs".into()));
    assert!(calls[1].args.contains(&"--assignee=@one,@two".into()));
    assert_eq!(calls[2].args, vec!["task", "view", "TASK-12", "--json"]);
}
#[tokio::test]
async fn omitted_create_values_are_not_replaced_with_an_adm_default_or_harness_configuration() {
    let f = Fixture::new(SAFE_CONFIG);
    f.scope.push(Script::output("1.57.4"));
    f.scope.push(Script::output(plain("TASK-13", "new task")));
    f.scope.push(Script::output(view(task("TASK-13"))));
    let response = result(f.call(IssueAction::Create { fields: fields() }).await);
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.scope.calls();
    for prefix in ["--status=", "--description=", "--labels=", "--assignee="] {
        assert!(!calls[1].args.iter().any(|a| a.starts_with(prefix)));
    }
}
#[tokio::test]
async fn title_only_backlog_update_omits_every_other_patch_and_preserves_native_fields() {
    let f = Fixture::new(SAFE_CONFIG);
    let before = task("TASK-1");
    let mut after = before.clone();
    after["title"] = "--title; `not a shell`".into();
    push_edit(&f, before, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-1"),
            patch: IssuePatch {
                title: Some("--title; `not a shell`".into()),
                ..Default::default()
            },
        })
        .await,
    );
    let ResultData::Issue(issue) = response.data else {
        panic!()
    };
    assert_eq!(
        issue.description.as_deref(),
        Some("Exact **Markdown**\n\nKeep it.")
    );
    assert_eq!(issue.labels[0].name, "bug");
    assert_eq!(issue.assignees[0].name, "@reader");
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 4);
    assert!(
        calls[2]
            .args
            .contains(&"--title=--title; `not a shell`".into())
    );
    for prefix in ["--description=", "--assignee=", "--label=", "--status="] {
        assert!(!calls[2].args.iter().any(|a| a.starts_with(prefix)));
    }
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.args.get(1).is_some_and(|v| v == "edit"))
            .count(),
        1
    );
}
#[tokio::test]
async fn backlog_clear_set_and_incremental_label_changes_use_native_single_call_semantics() {
    let f = Fixture::new(SAFE_CONFIG);
    let before = task("TASK-1");
    let mut after = before.clone();
    after["description"] = serde_json::Value::Null;
    after["labels"] = serde_json::json!([]);
    after["assignees"] = serde_json::json!([]);
    push_edit(&f, before, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-1"),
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
    let calls = f.scope.calls();
    for arg in ["--description=", "--clear-labels", "--assignee="] {
        assert!(calls[2].args.contains(&arg.into()));
    }
    let f = Fixture::new(SAFE_CONFIG);
    let before = task("TASK-1");
    let mut after = before.clone();
    after["labels"] = serde_json::json!(["docs"]);
    push_edit(&f, before, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-1"),
            patch: IssuePatch {
                labels: Some(CollectionPatch::Delta {
                    add: vec!["docs".into()],
                    remove: vec!["bug".into()],
                }),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.scope.calls();
    assert!(calls[2].args.contains(&"--add-label=docs".into()));
    assert!(calls[2].args.contains(&"--remove-label=bug".into()));
    assert!(!calls[2].args.iter().any(|a| a.starts_with("--label=")));
    let f = Fixture::new(SAFE_CONFIG);
    let before = task("TASK-1");
    let mut after = before.clone();
    let body = "New **Markdown**\n\nKeep paragraphs.";
    after["description"] = body.into();
    after["labels"] = serde_json::json!(["docs"]);
    after["assignees"] = serde_json::json!(["@one", "@two"]);
    push_edit(&f, before, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-1"),
            patch: IssuePatch {
                description: FieldPatch::Set(body.into()),
                labels: Some(CollectionPatch::Set {
                    values: vec!["docs".into()],
                }),
                assignees: Some(CollectionPatch::Set {
                    values: vec!["@one".into(), "@two".into()],
                }),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.scope.calls();
    for arg in [
        format!("--description={body}"),
        "--label=docs".into(),
        "--assignee=@one,@two".into(),
    ] {
        assert!(calls[2].args.contains(&arg));
    }
}
#[tokio::test]
async fn native_backlog_transition_preserves_the_requested_custom_state_without_closure_policy() {
    let f = Fixture::new(SAFE_CONFIG);
    let before = task("TASK-1");
    let mut after = before.clone();
    after["status"] = "Review Needed".into();
    push_edit(&f, before, after);
    let response = result(
        f.call(IssueAction::Transition {
            issue: f.reference("TASK-1"),
            status: NativeStatus {
                id: None,
                name: Some("Review Needed".into()),
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let calls = f.scope.calls();
    assert!(calls[2].args.contains(&"--status=Review Needed".into()));
    assert!(
        !calls
            .iter()
            .flat_map(|c| &c.args)
            .any(|arg| arg == "close" || arg == "claim" || arg == "sync")
    );
}
#[tokio::test]
async fn unsupported_backlog_patch_fields_or_incremental_assignees_reject_before_any_write() {
    for patch in [
        IssuePatch {
            assignees: Some(CollectionPatch::Delta {
                add: vec!["@one".into()],
                remove: vec![],
            }),
            ..Default::default()
        },
        IssuePatch {
            title: Some("must not partially apply".into()),
            provider_fields: std::collections::BTreeMap::from([(
                "unknown".into(),
                FieldPatch::Set(serde_json::json!(true)),
            )]),
            ..Default::default()
        },
        IssuePatch {
            labels: Some(CollectionPatch::Set {
                values: vec!["comma,label".into()],
            }),
            ..Default::default()
        },
    ] {
        let f = Fixture::new(SAFE_CONFIG);
        f.scope.push(Script::output("1.57.4"));
        let response = result(
            f.call(IssueAction::Update {
                issue: f.reference("TASK-1"),
                patch,
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Unsupported);
        assert_eq!(f.scope.calls().len(), 1);
    }
}
#[tokio::test]
async fn lost_unparseable_failed_or_unverified_native_create_never_replays_or_infers_from_current_fields()
 {
    for mode in 0..5 {
        let f = Fixture::new(SAFE_CONFIG);
        f.scope.push(Script::output("1.57.4"));
        let mut script = Script::output(if mode == 0 {
            "not a task receipt".into()
        } else {
            plain("TASK-12", "new task")
        });
        if mode == 1 {
            script.stdout = vec![PipeEvent::Error(ProcessError::possible(
                ProcessErrorKind::Protocol,
            ))];
        }
        if mode == 2 {
            script.exit = 1;
        }
        f.scope.push(script);
        if mode == 3 {
            f.scope.push(Script::output(
                "{\"schemaVersion\":1,\"kind\":\"task-view\",\"task\":{}}",
            ));
        }
        if mode == 4 {
            f.scope.push(Script::output(view(task("TASK-999"))));
        }
        let response = f.call(IssueAction::Create { fields: fields() }).await;
        assert!(matches!(
            response,
            agentic_delivery_manager::runner::issue_execution::IssueCallOutcome::Uncertain { .. }
        ));
        let calls = f.scope.calls();
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.args.get(1).is_some_and(|v| v == "create"))
                .count(),
            1
        );
        assert_eq!(calls.len(), if mode >= 3 { 3 } else { 2 });
    }
}
#[tokio::test]
async fn exact_native_references_include_legacy_alphanumeric_ids_but_alias_mismatch_is_not_a_write_authorization()
 {
    let f = Fixture::new(SAFE_CONFIG);
    f.script(&view(task("BACK-hardening_v2")));
    let response = result(
        f.call(IssueAction::Get {
            issue: f.reference("BACK-hardening_v2"),
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let f = Fixture::new(SAFE_CONFIG);
    f.script(&view(task("TASK-1")));
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-01"),
            patch: IssuePatch {
                title: Some("not applied".into()),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Failed);
    assert_eq!(f.scope.calls().len(), 2);
}
#[tokio::test]
async fn a_pinned_native_missing_task_diagnostic_is_not_an_empty_collection_or_permission_guess() {
    let f = Fixture::new(SAFE_CONFIG);
    f.scope.push(Script::output("1.57.4"));
    let mut missing = Script::output("");
    missing.exit = 1;
    missing.stderr=vec![PipeEvent::Bytes(b"Task TASK-404 not found. Task lookups read only the local working copy; use 'backlog browser' to see tasks from other branches.\n".to_vec())];
    f.scope.push(missing);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("TASK-404"),
            patch: IssuePatch {
                title: Some("not applied".into()),
                ..Default::default()
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::NotFound);
    assert_eq!(f.scope.calls().len(), 2);
}
