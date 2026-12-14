use agentic_delivery_manager::{
    load_factory, model::ResolvedFactory, run_store::RunStore, runner::records::*, triggers::*,
};
use std::{fs, path::Path};

const CONNECTIONS: &str = "\n[issue_trackers.github]\nprovider='github'\napi_base='https://api.github.com'\nrepository='example/project'\ncredential_env='ADM_NOT_RESOLVED'\n[issue_trackers.linear]\nprovider='linear'\napi_base='https://api.linear.app/graphql'\nteam='00000000-0000-4000-8000-000000000001'\nauthentication='api_key'\ncredential_env='ADM_NOT_RESOLVED_LINEAR'\n";
fn put(root: &Path, path: &str, value: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value).unwrap();
}
fn project(version: u32, settings: &str, expression: &str, args: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    put(
        root.path(),
        ".adm/project.toml",
        &format!("schema_version={version}\nname='triggers'\n{settings}"),
    );
    put(
        root.path(),
        ".adm/workflows/main.py",
        &format!(
            "from adm import workflow, terminal, manual_trigger, issue_trigger, and_, or_, status, label, match_all\nworkflow('flow', 'done', [terminal('done','Done','succeeded')], [], triggers={expression}{args})\n"
        ),
    );
    root
}
fn error(expression: &str, args: &str) -> String {
    load_factory(project(3, CONNECTIONS, expression, args).path())
        .unwrap_err()
        .to_string()
}
#[tokio::test]
async fn version_three_factory_header_store_roundtrip_and_legacy_api_preservation() {
    let root = project(3, "", "[manual_trigger('operator')]", "");
    let factory = load_factory(root.path()).unwrap();
    let bytes = factory.canonical_bytes().unwrap();
    let restored: ResolvedFactory = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.canonical_bytes().unwrap(), bytes);
    assert_eq!(factory, restored);
    assert!(factory.declaration_api.contains("def manual_trigger"));
    for example in ["proposal-factory", "issue-workflow"] {
        let old = load_factory(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("examples")
                .join(example),
        )
        .unwrap();
        assert_eq!(
            old.declaration_api,
            agentic_delivery_manager::evaluation::DECLARATION_API
        );
        assert!(
            !old.canonical_bytes()
                .unwrap()
                .windows(10)
                .any(|b| b == b"\"triggers\"")
        );
    }
    let header = FrozenRun::new(
        factory,
        "flow",
        RunId::new("v3").unwrap(),
        ProposalId::new("opaque").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    let store_root = tempfile::tempdir().unwrap();
    let store = RunStore::create(store_root.path(), header.clone())
        .await
        .unwrap();
    store.close().await.unwrap();
    assert_eq!(
        RunStore::inspect(store_root.path(), &header.run)
            .await
            .unwrap()
            .header,
        header
    );
    let reopened = RunStore::open(store_root.path(), &header.run, "project", "environment")
        .await
        .unwrap();
    reopened.close().await.unwrap();
}
#[test]
fn explicit_manual_issue_and_shared_connections_are_inert_and_workflow_local() {
    let root = project(
        3,
        CONNECTIONS,
        "[manual_trigger('operator'), issue_trigger('ready','github',and_(status(name='open'),or_(label('ready'),label('urgent')))), issue_trigger('linear','linear',match_all())]",
        "",
    );
    put(
        root.path(),
        ".adm/workflows/review.py",
        "from adm import workflow, terminal, issue_trigger, label\nworkflow('review','done',[terminal('done','Done','succeeded')],[],triggers=[issue_trigger('ready','github',label('review'))])",
    );
    let factory = load_factory(root.path()).unwrap();
    assert_eq!(factory.workflows["flow"].graph.triggers.len(), 3);
    assert!(manual_trigger(&factory, "flow", "operator").is_ok());
    assert!(manual_trigger(&factory, "review", "operator").is_err());
    assert!(manual_trigger(&factory, "flow", "ready").is_err());
    assert!(!root.path().join(".adm/state").exists());
}
#[test]
fn missing_empty_duplicate_unknown_and_malformed_triggers_fail_with_source() {
    for (triggers, expected) in [
        ("[]", "explicit starting triggers"),
        (
            "[manual_trigger('x'), manual_trigger('x')]",
            "duplicate trigger",
        ),
        ("[{'kind':'unknown','id':'x'}]", "unknown variant"),
        (
            "[issue_trigger('x','missing',label('ready'))]",
            "unknown trigger tracker",
        ),
        ("[issue_trigger('x','github',and_())]", "must not be empty"),
        (
            "[issue_trigger('x','github',{'kind':'label','lable':'ready'})]",
            "field",
        ),
        ("[issue_trigger('x','github',label(''))]", "nonempty"),
        (
            "[issue_trigger('x','github',label('ready'),reactivate_on_reentry='yes')]",
            "boolean",
        ),
    ] {
        let message = error(triggers, "");
        assert!(message.contains(expected), "{triggers}: {message}");
        assert!(message.contains("main.py"));
    }
    let root = project(3, "", "[manual_trigger('x')]", "");
    put(
        root.path(),
        ".adm/workflows/main.py",
        "from adm import workflow, terminal\nworkflow('flow','done',[terminal('done','Done','succeeded')],[])",
    );
    assert!(load_factory(root.path()).is_err());
}
#[test]
fn project_and_workflow_settings_inherit_and_fingerprint_without_runtime_reads() {
    let root = project(
        3,
        &format!("[trigger_defaults]\nbacklog='include'\n{CONNECTIONS}"),
        "[issue_trigger('x','github',label('ready'))]",
        ", backlog='ignore'",
    );
    let factory = load_factory(root.path()).unwrap();
    assert_eq!(
        effective_backlog(&factory, "flow").unwrap(),
        Backlog::Ignore
    );
    let mut inherited = factory.clone();
    inherited.workflows.get_mut("flow").unwrap().graph.backlog = None;
    assert_eq!(
        effective_backlog(&inherited, "flow").unwrap(),
        Backlog::Include
    );
    inherited.trigger_defaults.backlog = None;
    assert_eq!(
        effective_backlog(&inherited, "flow").unwrap(),
        Backlog::Ignore
    );
    let before = factory.fingerprint().unwrap();
    let mut changed = factory.clone();
    changed
        .workflows
        .get_mut("flow")
        .unwrap()
        .graph
        .triggers
        .clear();
    assert_ne!(changed.fingerprint().unwrap(), before);
    assert!(error("[manual_trigger('x')]", ", backlog='everything'").contains("variant"));
    for settings in [
        "[trigger_defaults]\nbacklog=true",
        "[trigger_defaults]\nunknown='ignore'",
    ] {
        assert!(load_factory(project(3, settings, "[manual_trigger('x')]", "").path()).is_err());
    }
}
#[test]
fn legacy_snapshots_reject_even_empty_or_null_trigger_extensions() {
    let mut header: serde_json::Value =
        serde_json::from_slice(include_bytes!("fixtures/issue-legacy-v1/frozen-run.json")).unwrap();
    header["starting"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<FrozenRun>(header.clone()).is_err());
    header["starting"] = serde_json::json!({"activation":"test", "trigger":"operator", "origin":{"kind":"manual","invocation":"test","issue":null}});
    assert!(serde_json::from_value::<FrozenRun>(header).is_err());
    let old = load_factory(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/issue-workflow"))
        .unwrap();
    let original = serde_json::to_value(old).unwrap();
    let mut extended = original.clone();
    extended["trigger_defaults"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<ResolvedFactory>(extended).is_err());
    for (field, value) in [
        ("triggers", serde_json::json!([])),
        ("backlog", serde_json::Value::Null),
    ] {
        let mut extended = original.clone();
        let workflow = extended["workflows"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        workflow["graph"][field] = value;
        assert!(serde_json::from_value::<ResolvedFactory>(extended).is_err());
    }
}
#[test]
fn version_boundaries_and_expression_size_fail_closed() {
    assert!(load_factory(project(99, "", "[manual_trigger('x')]", "").path()).is_err());
    for version in [1, 2] {
        assert!(
            load_factory(project(version, "", "[manual_trigger('operator')]", "").path())
                .unwrap_err()
                .to_string()
                .contains("schema_version = 3")
        );
        assert!(
            load_factory(project(version, "[trigger_defaults]\nbacklog='ignore'", "[]", "").path())
                .unwrap_err()
                .to_string()
                .contains("schema_version = 3")
        );
    }
    let mut criteria = Criteria::MatchAll;
    for _ in 0..18 {
        criteria = Criteria::And {
            conditions: vec![criteria],
        };
    }
    assert!(criteria.validate("github").is_err());
    assert!(
        Criteria::Or {
            conditions: vec![Criteria::MatchAll; 129]
        }
        .validate("github")
        .is_err()
    );
}
