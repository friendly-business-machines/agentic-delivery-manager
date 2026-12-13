use agentic_delivery_manager::{
    issues::{
        beads::BeadsAdapter,
        integrations::*,
        process::{fake::*, *},
        *,
    },
    runner::{
        issue_execution::{IssueCallOutcome, IssueExecutor},
        issue_records::*,
        records::*,
    },
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
const YAML: &str = "dolt.mode: embedded\nrouting.mode: explicit\nrouting.default: .\ndolt.auto-start: false\ndolt.auto-push: false\nbackup.enabled: false\nimport.auto: false\nexport.auto: false\nexport.git-add: false\nno-hooks: true\n";
struct Fixture {
    root: tempfile::TempDir,
    scope: Arc<FakeProcessScope>,
    connection: TrackerConnection,
    executor: TrackerIntegrations,
    next: AtomicU64,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("tracker/.beads")).unwrap();
        std::fs::write(root.path().join("tracker/.beads/config.yaml"), YAML).unwrap();
        std::fs::write(root.path().join("tracker/.beads/metadata.json"),r#"{"backend":"dolt","dolt_mode":"embedded","dolt_database":"project","project_id":"project-uuid"}"#).unwrap();
        let connection = TrackerConnection::Beads {
            root: "tracker".into(),
            executable: Some("explicit-bd".into()),
        };
        let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
        let port = Arc::new(
            NativeProcessPort::new(
                &connection,
                cap_std::fs::Dir::open_ambient_dir(root.path(), cap_std::ambient_authority())
                    .unwrap(),
                NativeEnvironment::new(BTreeMap::new()).unwrap(),
                Some(scope.clone()),
                ProcessLimits::default(),
            )
            .unwrap(),
        );
        let adapter = Arc::new(BeadsAdapter::new(port).unwrap());
        let executor = TrackerIntegrations::new(
            BTreeMap::from([(
                "primary".into(),
                (connection.clone(), adapter as Arc<dyn TrackerAdapter>),
            )]),
            IntegrationLimits::default(),
        )
        .unwrap();
        Self {
            root,
            scope,
            connection,
            executor,
            next: AtomicU64::new(0),
        }
    }
    fn reference(&self, id: &str) -> IssueRef {
        IssueRef {
            connection: "primary".into(),
            provider: Provider::Beads,
            scope: self.connection.scope().unwrap(),
            native: NativeIssueId::Local { id: id.into() },
        }
    }
    fn version(&self) {
        self.scope.push(Script::output(envelope(
            serde_json::json!({"version":"1.4.0","build":"fixture"}),
        )));
    }
    async fn call(&self, action: IssueAction) -> IssueResult {
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let request = IssueRequest {
            schema_version: 1,
            connection: "primary".into(),
            action,
        };
        let prepared = PreparedIssueRequest {
            schema_version: 1,
            run: RunId::new("run").unwrap(),
            visit: VisitId::new(format!("visit-{n}")).unwrap(),
            operation: OperationId::new(format!("operation-{n}")).unwrap(),
            request_fingerprint: issue_digest(&request).unwrap(),
            connection_fingerprint: issue_digest(&self.connection).unwrap(),
            request,
            binding_snapshot: None,
        };
        match self
            .executor
            .execute(&prepared, &self.connection, None)
            .await
            .unwrap()
        {
            IssueCallOutcome::Confirmed { result, .. } => *result,
            IssueCallOutcome::Sanitized { result, .. } => result.into_result(),
            _ => panic!("expected definitive read evidence"),
        }
    }
}
fn envelope(data: serde_json::Value) -> String {
    serde_json::json!({"schema_version":1,"data":data}).to_string()
}
fn issue(id: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"title":"Native Beads issue","description":"**Markdown**\n\nBody.","status":"blocked","labels":["bug"],"assignee":"reader","issue_type":"task","priority":2})
}
#[tokio::test]
async fn beads_reads_use_exact_existing_scope_versioned_json_and_strict_readonly_not_ready_or_claim()
 {
    let f = Fixture::new();
    f.version();
    f.scope
        .push(Script::output(envelope(serde_json::json!([issue(
            "bd-abc"
        )]))));
    let response = f
        .call(IssueAction::List {
            query: IssueQuery {
                statuses: vec![NativeStatus {
                    id: None,
                    name: Some("blocked".into()),
                }],
                labels: vec!["bug".into()],
                ..Default::default()
            },
        })
        .await;
    assert_eq!(response.outcome, Outcome::Succeeded);
    let ResultData::Issues(page) = response.data else {
        panic!()
    };
    assert_eq!(page.items[0].status.name.as_deref(), Some("blocked"));
    assert_eq!(page.items[0].reference, f.reference("bd-abc"));
    let calls = f.scope.calls();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        assert_eq!(call.environment["BEADS_DIR"], ".beads");
        assert_eq!(call.environment["BD_JSON_ENVELOPE"], "1");
        assert_eq!(call.environment["BD_DOLT_SHARED_SERVER"], "false");
        assert!(call.args.contains(&"--readonly".into()));
        assert!(call.args.contains(&"--json".into()));
        assert!(
            !call
                .args
                .iter()
                .any(|a| matches!(a.as_str(), "ready" | "claim" | "init" | "start" | "sync"))
        );
    }
    assert!(calls[1].args.contains(&"--limit=101".into()));
    f.version();
    f.scope
        .push(Script::output(envelope(serde_json::json!([issue(
            "bd-abc"
        )]))));
    let response = f
        .call(IssueAction::Get {
            issue: f.reference("bd-abc"),
        })
        .await;
    assert!(matches!(response.data, ResultData::Issue(_)));
}
#[tokio::test]
async fn beads_limit_lookahead_reports_incompleteness_instead_of_fabricating_an_embedded_cursor() {
    let f = Fixture::new();
    f.version();
    f.scope.push(Script::output(envelope(serde_json::json!([
        issue("bd-one"),
        issue("bd-two")
    ]))));
    let response = f
        .call(IssueAction::List {
            query: IssueQuery {
                page: PageRequest {
                    size: 1,
                    continuation: None,
                },
                ..Default::default()
            },
        })
        .await;
    let ResultData::Issues(page) = response.data else {
        panic!()
    };
    assert_eq!(page.items.len(), 1);
    assert!(matches!(page.completeness, Completeness::Incomplete { .. }));
    assert!(page.continuation.is_none());
    assert!(f.scope.calls()[1].args.contains(&"--limit=2".into()));
}
#[tokio::test]
async fn beads_text_is_an_explicit_query_value_and_native_custom_status_metadata_is_not_mapped_to_a_lifecycle()
 {
    let f = Fixture::new();
    f.version();
    f.scope
        .push(Script::output(envelope(serde_json::json!([issue(
            "bd-abc"
        )]))));
    let text = "--claim-next; $(not a shell)";
    let response = f
        .call(IssueAction::List {
            query: IssueQuery {
                text: Some(text.into()),
                ..Default::default()
            },
        })
        .await;
    assert_eq!(response.outcome, Outcome::Succeeded);
    assert_eq!(f.scope.calls()[1].args[0], "search");
    assert!(f.scope.calls()[1].args.contains(&format!("--query={text}")));
    f.version();
    f.scope.push(Script::output(envelope(
        serde_json::json!({"key":"status.custom","value":"needs-review:wip,waiting:active"}),
    )));
    let response = f
        .call(IssueAction::Metadata {
            categories: vec![MetadataKind::Statuses, MetadataKind::Assignees],
            page: PageRequest::default(),
        })
        .await;
    let ResultData::Metadata(metadata) = response.data else {
        panic!()
    };
    assert!(
        metadata.categories[&MetadataKind::Statuses]
            .items
            .iter()
            .any(|e| e.name == "needs-review")
    );
    assert!(metadata.unavailable.contains_key(&MetadataKind::Assignees));
}
#[tokio::test]
async fn beads_configuration_cannot_select_ancestors_routes_dotenv_auto_start_or_unverified_proxy_topology()
 {
    for path in ["redirect", ".env", "routes.jsonl"] {
        let f = Fixture::new();
        std::fs::write(
            f.root.path().join("tracker/.beads").join(path),
            "unsafe-selection",
        )
        .unwrap();
        let response = f.call(IssueAction::Capabilities).await;
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(f.scope.calls().is_empty());
    }
    for setting in [
        "dolt.auto-start: false",
        "import.auto: false",
        "dolt.auto-push: false",
        "export.git-add: false",
        "no-hooks: true",
    ] {
        let f = Fixture::new();
        std::fs::write(
            f.root.path().join("tracker/.beads/config.yaml"),
            YAML.replace(
                setting,
                &setting
                    .replace("false", "true")
                    .replace("no-hooks: true", "no-hooks: false"),
            ),
        )
        .unwrap();
        let response = f.call(IssueAction::Capabilities).await;
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(f.scope.calls().is_empty());
    }
    let f = Fixture::new();
    std::fs::write(
        f.root.path().join("tracker/.beads/metadata.json"),
        r#"{"dolt_mode":"proxied-server","dolt_database":"project","project_id":"project-uuid"}"#,
    )
    .unwrap();
    let response = f.call(IssueAction::Capabilities).await;
    assert_eq!(response.outcome, Outcome::Unsupported);
    assert!(response.error.unwrap().message.contains("db-proxy-child"));
    assert!(f.scope.calls().is_empty());
    let f = Fixture::new();
    std::fs::remove_file(f.root.path().join("tracker/.beads/metadata.json")).unwrap();
    std::fs::create_dir_all(f.root.path().join(".beads")).unwrap();
    std::fs::write(f.root.path().join(".beads/metadata.json"), "{}").unwrap();
    let response = f.call(IssueAction::Capabilities).await;
    assert_eq!(response.outcome, Outcome::Failed);
    assert!(f.scope.calls().is_empty());
}
#[tokio::test]
async fn beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback() {
    for missing_tool in [true, false] {
        let f = Fixture::new();
        let metadata = f.root.path().join("tracker/.beads/metadata.json");
        let config = f.root.path().join("tracker/.beads/config.yaml");
        std::fs::write(&metadata,r#"{"backend":"dolt","dolt_mode":"server","dolt_database":"project","project_id":"project-uuid","dolt_server_host":"127.0.0.1","dolt_server_port":3310}"#).unwrap();
        std::fs::write(
            &config,
            format!(
                "{}dolt.host: 127.0.0.1\ndolt.port: 3310\n",
                YAML.replace("dolt.mode: embedded", "dolt.mode: server")
            ),
        )
        .unwrap();
        let original_metadata = std::fs::read(&metadata).unwrap();
        let original_config = std::fs::read(&config).unwrap();
        if missing_tool {
            let mut missing = Script::output("");
            missing.launch_error = Some(ProcessError::not_started(
                ProcessErrorKind::ExecutableMissing,
            ));
            f.scope.push(missing);
        } else {
            f.version();
            let mut unavailable = Script::output("");
            unavailable.exit = 1;
            unavailable.stderr = vec![PipeEvent::Bytes(
                b"connection refused: prestarted server unavailable".to_vec(),
            )];
            f.scope.push(unavailable);
        }
        let response = f
            .call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await;
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(matches!(response.data, ResultData::None));
        let error = response.error.unwrap();
        assert_eq!(error.kind, ErrorKind::Transport);
        assert!(error.message.contains(if missing_tool {
            "ExecutableMissing"
        } else {
            "existing store/service configuration"
        }));
        let calls = f.scope.calls();
        assert_eq!(calls.len(), if missing_tool { 1 } else { 2 });
        assert_eq!(calls[0].args, ["version", "--json", "--readonly"]);
        if !missing_tool {
            assert_eq!(
                calls[1].args,
                ["list", "--limit=101", "--json", "--readonly"]
            );
        }
        for call in &calls {
            assert_eq!(call.program, "explicit-bd");
            assert!(call.stdin_closed);
            assert!(!call.inherit_environment);
            assert_eq!(call.environment["BEADS_DIR"], ".beads");
            assert!(call.args.contains(&"--readonly".into()));
            assert!(!call.args.iter().any(|a| matches!(
                a.as_str(),
                "install"
                    | "init"
                    | "start"
                    | "server"
                    | "db-proxy-child"
                    | "sync"
                    | "git"
                    | "ready"
                    | "claim"
            )));
        }
        assert_eq!(std::fs::read(&metadata).unwrap(), original_metadata);
        assert_eq!(std::fs::read(&config).unwrap(), original_config);
        assert_eq!(
            std::fs::read_dir(f.root.path().join("tracker/.beads"))
                .unwrap()
                .count(),
            2
        );
    }
}
#[test]
fn beads_source_provenance_pins_the_redirected_repository_json_corpus_and_distinct_readonly_policies()
 {
    let source: serde_json::Value =
        serde_json::from_slice(include_bytes!("fixtures/beads-v1.4.0/source-protocol.json"))
            .unwrap();
    assert_eq!(
        source["revision"],
        agentic_delivery_manager::issues::beads::BEADS_SOURCE
    );
    assert_eq!(source["tag"], "v1.4.0");
    assert!(
        source["original_repository"]
            .as_str()
            .unwrap()
            .contains("steveyegge")
    );
    assert!(
        source["repository"]
            .as_str()
            .unwrap()
            .contains("gastownhall")
    );
    assert_eq!(
        source["official_envelope_corpus"]["version.json"]["schema_version"],
        1
    );
    let excerpts = source["excerpts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["text"].as_str().unwrap())
        .collect::<String>();
    for evidence in [
        "disableAutoStart: strictReadonly",
        "BD_JSON_ENVELOPE",
        "proxy capability",
        "CREATE DATABASE",
        "ProxyExecutable",
        "bd db-proxy-child",
        "--offset is only supported",
    ] {
        assert!(
            excerpts.contains(evidence),
            "missing source evidence: {evidence}"
        );
    }
}
#[tokio::test]
async fn missing_or_invalid_beads_json_never_fabricates_empty_success() {
    for body in [
        "[]",
        r#"{"schema_version":2,"data":[]}"#,
        r#"{"schema_version":1}"#,
        r#"{"schema_version":1,"data":[{"id":"bd-x"}]}"#,
    ] {
        let f = Fixture::new();
        f.version();
        f.scope.push(Script::output(body));
        let response = f
            .call(IssueAction::List {
                query: IssueQuery::default(),
            })
            .await;
        assert_eq!(response.outcome, Outcome::Failed);
        assert!(matches!(response.data, ResultData::None));
    }
}
