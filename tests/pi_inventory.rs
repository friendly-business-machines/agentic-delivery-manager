#[cfg(unix)]
#[path = "support/protocol_fixture.rs"]
mod fixture;
use agentic_delivery_manager::adapters::{
    contracts::Sha256Digest, pi::inventory::*, skills::MaterializedSkill,
};
use serde_json::{Value, json};
fn selected() -> Vec<MaterializedSkill> {
    vec![MaterializedSkill {
        name: "frozen".into(),
        digest: Sha256Digest::bytes(b"captured skill"),
        skill_file: std::env::temp_dir().join("owned-captured-skill/SKILL.md"),
    }]
}
fn response() -> Value {
    let mut value: Value =
        serde_json::from_str(include_str!("fixtures/pi/1.6.1/get-commands.json")).unwrap();
    value["data"]["commands"][0]["sourceInfo"]["path"] = json!(selected()[0].skill_file);
    value
}
#[test]
fn exact_cli_inventory_matches_frozen_names_and_paths_without_loading_anything() {
    let value = response();
    let first = validate_inventory(value.clone(), &selected()).unwrap();
    assert_eq!(first.count(), 1);
    let bytes = serde_json::to_vec(&value).unwrap();
    assert_eq!(
        first,
        validate_inventory_bytes(&bytes, &selected()).unwrap()
    );
    let mut empty = value;
    empty["data"]["commands"] = json!([]);
    assert_eq!(validate_inventory(empty.clone(), &[]).unwrap().count(), 0);
    assert!(validate_inventory(empty, &selected()).is_err());
    assert!(validate_inventory(response(), &[]).is_err());
}
#[test]
fn ambient_user_project_package_extensions_and_templates_are_not_silently_filtered() {
    for origin in [
        "user",
        "project",
        "package",
        "auto",
        "extension",
        "prompt",
        "base-dir",
    ] {
        let mut value = response();
        let command = &mut value["data"]["commands"][0];
        match origin {
            "user" | "project" => {
                command["sourceInfo"]["scope"] = json!(origin);
                command["sourceInfo"]["source"] = json!("local");
            }
            "package" => command["sourceInfo"]["origin"] = json!("package"),
            "auto" => command["sourceInfo"]["source"] = json!("auto"),
            "extension" | "prompt" => command["source"] = json!(origin),
            _ => command["sourceInfo"]["baseDir"] = json!("/ambient/package"),
        }
        assert!(validate_inventory(value, &selected()).is_err(), "{origin}");
    }
}
#[test]
fn duplicate_shadowed_unexpected_and_missing_names_or_paths_block_before_prompting() {
    let mut expected = selected();
    let mut other = expected[0].clone();
    other.name = "other".into();
    other.skill_file = std::env::temp_dir().join("owned-other/SKILL.md");
    expected.push(other);
    let mut duplicate = response();
    let command = duplicate["data"]["commands"][0].clone();
    duplicate["data"]["commands"]
        .as_array_mut()
        .unwrap()
        .push(command);
    assert!(validate_inventory(duplicate, &expected).is_err());
    for mode in ["shadow", "unexpected", "missing", "relative", "wrong-kind"] {
        let mut value = response();
        let command = &mut value["data"]["commands"][0];
        match mode {
            "shadow" => {
                command["sourceInfo"]["path"] =
                    json!(std::env::temp_dir().join("another-shadowed-skill/SKILL.md"))
            }
            "unexpected" => command["name"] = json!("skill:ambient"),
            "missing" => value["data"]["commands"] = json!([]),
            "relative" => command["sourceInfo"]["path"] = json!("SKILL.md"),
            _ => command["source"] = json!("unknown"),
        };
        assert!(validate_inventory(value, &selected()).is_err(), "{mode}");
    }
    let repeated = vec![selected()[0].clone(), selected()[0].clone()];
    assert!(validate_inventory(response(), &repeated).is_err());
}
#[test]
fn incompatible_shapes_duplicate_keys_and_failed_or_oversized_records_remain_diagnostics() {
    for mode in [
        "failed",
        "wrong-command",
        "no-source",
        "unknown-field",
        "no-id",
        "no-commands",
    ] {
        let mut value = response();
        match mode {
            "failed" => {
                value["success"] = json!(false);
                value["error"] = json!("SECRET-NATIVE-ERROR");
            }
            "wrong-command" => value["command"] = json!("another"),
            "no-source" => {
                value["data"]["commands"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("sourceInfo");
            }
            "unknown-field" => value["data"]["commands"][0]["execute"] = json!(true),
            "no-id" => {
                value.as_object_mut().unwrap().remove("id");
            }
            _ => {
                value["data"].as_object_mut().unwrap().remove("commands");
            }
        }
        let error = validate_inventory(value, &selected()).unwrap_err();
        assert!(!error.contains("SECRET-NATIVE-ERROR"));
    }
    assert!(validate_inventory_bytes(br#"{"type":"response","type":"response"}"#, &[]).is_err());
    assert!(validate_inventory_bytes(&vec![b' '; 1024 * 1024 + 1], &[]).is_err());
}
#[test]
fn corpus_retains_version_source_and_noncertification_provenance() {
    let doc = include_str!("fixtures/pi/1.6.1/README.md");
    for phrase in [
        "1.6.1",
        "not a recording or certification",
        "getSkills().skills",
        "enableSkillCommands",
        "cli",
        "temporary",
        "includeDefaults: false",
        "ac22c3fc51f351427a575a703706bc72a191271d736fdd213c55a7e4ca50e20e",
    ] {
        assert!(doc.contains(phrase), "missing fixture provenance {phrase}");
    }
}
#[cfg(unix)]
#[tokio::test]
async fn inventory_query_uses_correlated_native_control_before_any_prompt_and_binds_the_scope() {
    use agentic_delivery_manager::adapters::{
        pi::inventory::verify_native_inventory, skills::*, transport::TransportOptions,
    };
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let materialized = materialize(
        root.path(),
        Default::default(),
        PathHost::Unix,
        MaterializationLimits::default(),
    )
    .await
    .unwrap();
    let (peer, _events, owner) = fixture::attached(TransportOptions::default());
    let verified = verify_native_inventory(&peer, &materialized, &[])
        .await
        .unwrap();
    assert_eq!(verified.scope(), peer.scope());
    assert_eq!(verified.snapshot().count(), 0);
    let report = owner.close().await.unwrap();
    assert_eq!(report.exit.unwrap().code, Some(0)); // Native exit is NOT scope quiescence proof.
}
