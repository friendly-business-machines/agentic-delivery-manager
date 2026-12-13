use agentic_delivery_manager::{
    issues::TrackerConnection,
    model::ResolvedFactory,
    run_store::RunStore,
    runner::records::{FrozenRun, ProposalId, RunId},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

fn legacy_bytes() -> &'static [u8] {
    include_bytes!("fixtures/issue-legacy-v1/factory.canonical.json")
}
fn legacy() -> ResolvedFactory {
    serde_json::from_slice(legacy_bytes()).unwrap()
}
fn connections() -> BTreeMap<String, TrackerConnection> {
    BTreeMap::from([(
        "primary".into(),
        TrackerConnection::Github {
            api_base: "https://api.github.com".into(),
            repository: "example/project".into(),
            credential_env: "ADM_GITHUB_TOKEN".into(),
        },
    )])
}
fn version_two() -> ResolvedFactory {
    let mut factory = legacy();
    factory.schema_version = 2;
    factory.issue_trackers = connections();
    factory
}
#[test]
fn explicit_legacy_wire_stays_byte_identical_without_default_tracker_fields() {
    let factory = legacy();
    assert!(factory.issue_trackers.is_empty());
    assert_eq!(factory.canonical_bytes().unwrap(), legacy_bytes());
    assert!(
        !serde_json::to_value(factory)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("issue_trackers")
    );
    let header: FrozenRun =
        serde_json::from_slice(include_bytes!("fixtures/issue-legacy-v1/frozen-run.json")).unwrap();
    assert_eq!(
        serde_json::to_vec(&header).unwrap(),
        include_bytes!("fixtures/issue-legacy-v1/frozen-run.json")
    );
    header.validate().unwrap();
}
#[test]
fn version_two_factory_and_header_have_an_explicit_deterministic_wire() {
    let factory = version_two();
    let bytes = factory.canonical_bytes().unwrap();
    let restored: ResolvedFactory = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored, factory);
    assert_eq!(restored.canonical_bytes().unwrap(), bytes);
    assert_eq!(
        restored.fingerprint().unwrap(),
        factory.fingerprint().unwrap()
    );
    assert_ne!(
        factory.fingerprint().unwrap(),
        legacy().fingerprint().unwrap()
    );
    let header = FrozenRun::new(
        factory,
        "proposal-delivery",
        RunId::new("version-two").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    assert_eq!(header.format_version, 2);
    header.validate().unwrap();
    let restored: FrozenRun =
        serde_json::from_slice(&serde_json::to_vec(&header).unwrap()).unwrap();
    assert_eq!(restored, header);
    restored.validate().unwrap();
}
#[test]
fn unsupported_versions_mixed_headers_unknown_fields_and_cross_version_extensions_fail_closed() {
    let mut factory = legacy();
    factory.schema_version = 99;
    assert!(factory.canonical_bytes().is_err());
    let mut wire: Value = serde_json::from_slice(legacy_bytes()).unwrap();
    wire["schema_version"] = json!(99);
    assert!(serde_json::from_value::<ResolvedFactory>(wire.clone()).is_err());
    wire["schema_version"] = json!(1);
    wire["issue_trackers"] = json!({});
    assert!(serde_json::from_value::<ResolvedFactory>(wire.clone()).is_err());
    wire["issue_trackers"] = Value::Null;
    assert!(serde_json::from_value::<ResolvedFactory>(wire).is_err());
    let mut wire: Value = serde_json::from_slice(legacy_bytes()).unwrap();
    wire["schema_version"] = json!(2);
    assert!(serde_json::from_value::<ResolvedFactory>(wire).is_err());
    let mut wire = serde_json::to_value(version_two()).unwrap();
    wire["issue_trackers"]["primary"]["token"] = json!("inline-secret");
    assert!(serde_json::from_value::<ResolvedFactory>(wire).is_err());
    let mut wire: Value = serde_json::from_slice(legacy_bytes()).unwrap();
    wire["unknown"] = json!(true);
    assert!(serde_json::from_value::<ResolvedFactory>(wire).is_err());
    let mut factory = legacy();
    factory.issue_trackers = connections();
    assert!(factory.canonical_bytes().is_err());
    let mut header: Value =
        serde_json::from_slice(include_bytes!("fixtures/issue-legacy-v1/frozen-run.json")).unwrap();
    for version in [0, 2, 99] {
        header["format_version"] = json!(version);
        assert!(serde_json::from_value::<FrozenRun>(header.clone()).is_err());
    }
    header["format_version"] = json!(1);
    header["extra"] = json!(true);
    assert!(serde_json::from_value::<FrozenRun>(header).is_err());
}
#[tokio::test]
async fn wire_support_cannot_write_version_two_payloads_into_version_one_sqlite() {
    let root = tempfile::tempdir().unwrap();
    let header = FrozenRun::new(
        version_two(),
        "proposal-delivery",
        RunId::new("version-two").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap();
    let store = RunStore::create(root.path(), header.clone()).await.unwrap();
    let directory = store.directory().to_path_buf();
    store.close().await.unwrap();
    let db = rusqlite::Connection::open(directory.join("run.sqlite3")).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        RunStore::inspect(root.path(), &header.run)
            .await
            .unwrap()
            .header,
        header
    );
    // Existing manifests still retain their original version and semantics.
    let factory =
        agentic_delivery_manager::load_factory(Path::new("examples/proposal-factory")).unwrap();
    assert_eq!(factory.schema_version, 1);
}
