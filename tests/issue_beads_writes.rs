#[path = "support/beads.rs"]
mod beads;
use agentic_delivery_manager::{
    issues::{
        process::{fake::*, *},
        *,
    },
    runner::issue_execution::IssueCallOutcome,
};
pub use beads::*;
fn fields() -> CreateFields {
    CreateFields {
        title: "new native task".into(),
        description: None,
        status: None,
        labels: vec![],
        assignees: vec![],
        provider_fields: Default::default(),
    }
}
fn update_scripts(f: &Fixture, after: serde_json::Value) {
    f.version();
    f.scope
        .push(Script::output(envelope(serde_json::json!([issue(
            "bd-one"
        )]))));
    f.scope
        .push(Script::output(envelope(serde_json::json!([after]))));
}
#[tokio::test]
async fn beads_create_has_one_json_attributable_mutation_with_literal_fields_and_explicit_current_repo()
 {
    let f = Fixture::new();
    let title = "--claim-next; $(not a shell)";
    let body = "**Body**\n\nTwo paragraphs.";
    let mut created = issue("bd-created");
    created["title"] = title.into();
    created["description"] = body.into();
    created["status"] = "needs-review".into();
    f.version();
    f.states();
    f.scope.push(Script::output(envelope(created)));
    let response = result(
        f.call(IssueAction::Create {
            fields: CreateFields {
                title: title.into(),
                description: Some(body.into()),
                status: Some(NativeStatus {
                    id: None,
                    name: Some("needs-review".into()),
                }),
                labels: vec!["bug".into()],
                assignees: vec!["reader".into()],
                provider_fields: Default::default(),
            },
        })
        .await,
    );
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Issue(issue) = response.data else {
        panic!()
    };
    assert_eq!(issue.reference, f.reference("bd-created"));
    assert_eq!(issue.status.name.as_deref(), Some("needs-review"));
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[2].args[0], "create");
    assert!(calls[2].args.contains(&"--repo=.".into()));
    assert!(calls[2].args.contains(&format!("--title={title}")));
    assert!(calls[2].args.contains(&format!("--description={body}")));
    assert!(!calls[2].args.contains(&"--readonly".into()));
    assert!(calls[0].args.contains(&"--readonly".into()));
    assert!(calls[1].args.contains(&"--readonly".into()));
}
#[tokio::test]
async fn beads_title_update_omits_description_labels_assignee_and_does_not_force_or_claim() {
    let f = Fixture::new();
    let mut after = issue("bd-one");
    after["title"] = "New title".into();
    update_scripts(&f, after);
    let response = result(
        f.call(IssueAction::Update {
            issue: f.reference("bd-one"),
            patch: IssuePatch {
                title: Some("New title".into()),
                ..Default::default()
            },
        })
        .await,
    );
    let ResultData::Issue(issue) = response.data else {
        panic!()
    };
    assert_eq!(issue.description.as_deref(), Some("**Markdown**\n\nBody."));
    assert_eq!(issue.labels[0].name, "bug");
    assert_eq!(issue.assignees[0].name, "reader");
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 3);
    for arg in [
        "--description=",
        "--set-labels=",
        "--assignee=",
        "--claim",
        "--force",
    ] {
        assert!(!calls[2].args.iter().any(|a| a.starts_with(arg)));
    }
}
#[tokio::test]
async fn beads_native_label_set_delta_and_single_assignee_clear_are_not_read_modify_write_emulation()
 {
    for clear in [true, false] {
        let f = Fixture::new();
        let mut after = issue("bd-one");
        after["labels"] = if clear {
            serde_json::json!([])
        } else {
            serde_json::json!(["docs"])
        };
        after["assignee"] = "".into();
        after["description"] = "".into();
        update_scripts(&f, after);
        let response = result(
            f.call(IssueAction::Update {
                issue: f.reference("bd-one"),
                patch: IssuePatch {
                    description: FieldPatch::Clear,
                    labels: Some(if clear {
                        CollectionPatch::Set { values: vec![] }
                    } else {
                        CollectionPatch::Delta {
                            add: vec!["docs".into()],
                            remove: vec!["bug".into()],
                        }
                    }),
                    assignees: Some(CollectionPatch::Set { values: vec![] }),
                    ..Default::default()
                },
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        let calls = f.scope.calls();
        assert!(calls[2].args.contains(&"--description=".into()));
        assert!(calls[2].args.contains(&"--assignee=".into()));
        if clear {
            assert!(calls[2].args.contains(&"--set-labels=".into()));
        } else {
            assert!(calls[2].args.contains(&"--add-label=docs".into()));
            assert!(calls[2].args.contains(&"--remove-label=bug".into()));
        }
        assert_eq!(calls.iter().filter(|c| c.args[0] == "update").count(), 1);
    }
}
#[tokio::test]
async fn beads_explicit_native_state_changes_never_add_auto_continue_claim_next_heartbeat_or_ready_calls()
 {
    for name in ["needs-review", "in_progress", "closed", "open"] {
        let f = Fixture::new();
        let mut after = issue("bd-one");
        after["status"] = name.into();
        f.version();
        f.states();
        f.scope
            .push(Script::output(envelope(serde_json::json!([issue(
                "bd-one"
            )]))));
        f.scope
            .push(Script::output(envelope(serde_json::json!([after]))));
        let response = result(
            f.call(IssueAction::Transition {
                issue: f.reference("bd-one"),
                status: NativeStatus {
                    id: None,
                    name: Some(name.into()),
                },
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Succeeded);
        let calls = f.scope.calls();
        assert_eq!(calls.len(), 4);
        assert!(calls[3].args.contains(&format!("--status={name}")));
        for arg in calls.iter().flat_map(|c| &c.args) {
            assert!(!matches!(
                arg.as_str(),
                "--continue"
                    | "--claim-next"
                    | "--claim"
                    | "ready"
                    | "heartbeat"
                    | "reclaim"
                    | "sync"
            ));
        }
    }
}
#[tokio::test]
async fn unsupported_beads_fields_multiple_assignees_and_stdin_sentinels_fail_before_any_write() {
    for patch in [
        IssuePatch {
            assignees: Some(CollectionPatch::Set {
                values: vec!["one".into(), "two".into()],
            }),
            ..Default::default()
        },
        IssuePatch {
            assignees: Some(CollectionPatch::Delta {
                add: vec!["one".into()],
                remove: vec![],
            }),
            ..Default::default()
        },
        IssuePatch {
            description: FieldPatch::Set("-".into()),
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
    ] {
        let f = Fixture::new();
        f.version();
        let response = result(
            f.call(IssueAction::Update {
                issue: f.reference("bd-one"),
                patch,
            })
            .await,
        );
        assert_eq!(response.outcome, Outcome::Unsupported);
        assert_eq!(f.scope.calls().len(), 1);
    }
}
#[tokio::test]
async fn missing_or_stale_beads_version_markers_do_not_trigger_native_store_migration() {
    for missing in [true, false] {
        let f = Fixture::new();
        let marker = f.root.path().join("tracker/.beads/.local_version");
        if missing {
            std::fs::remove_file(marker).unwrap();
        } else {
            std::fs::write(marker, "1.3.0").unwrap();
        }
        let response = result(f.call(IssueAction::Create { fields: fields() }).await);
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(f.scope.calls().is_empty());
    }
}
#[tokio::test]
async fn uncertain_beads_create_or_update_output_never_replays_a_write_or_uses_matching_current_fields()
 {
    for update in [false, true] {
        for mode in 0..4 {
            let f = Fixture::new();
            f.version();
            if update {
                f.scope
                    .push(Script::output(envelope(serde_json::json!([issue(
                        "bd-one"
                    )]))));
            } else {
                f.states();
            }
            let mut script = Script::output(if mode == 0 {
                "not JSON".into()
            } else if update {
                envelope(serde_json::json!([issue("bd-other")]))
            } else {
                envelope(serde_json::json!({}))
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
            let response = f
                .call(if update {
                    IssueAction::Update {
                        issue: f.reference("bd-one"),
                        patch: IssuePatch {
                            title: Some("new".into()),
                            ..Default::default()
                        },
                    }
                } else {
                    IssueAction::Create { fields: fields() }
                })
                .await;
            assert!(matches!(response, IssueCallOutcome::Uncertain { .. }));
            let calls = f.scope.calls();
            assert_eq!(calls.len(), 3);
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c.args[0].as_str(), "create" | "update"))
                    .count(),
                1
            );
        }
    }
}
