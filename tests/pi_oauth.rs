#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "support/live_fixture.rs"]
mod fixture;
use agentic_delivery_manager::{
    adapters::{
        ledger::OperationStage, pi::oauth::*, pi::profile::OAUTH_LOW_PROFILE,
        scope::CredentialProvider,
    },
    model::*,
    runner::{Options, fakes::FakeContexts},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
fn source(path: &std::path::Path, expires: u64) {
    fs::write(path,serde_json::to_vec(&serde_json::json!({"openai-codex":{"type":"oauth","access":"SYNTHETIC-ACCESS","refresh":"NEVER-COPY-REFRESH","expires":expires,"accountId":"PRIVATE-ACCOUNT"},"other":{"type":"api_key","key":"NEVER-COPY-OTHER"}})).unwrap()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
fn expiry() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 60 * 60 * 1000
}
#[tokio::test]
async fn explicit_subscription_lease_filters_other_credentials_and_never_modifies_the_login() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("auth.json");
    source(&path, expiry());
    let before = fs::read(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let provider = FileAccessProvider::new("approved".into(), path.clone()).unwrap();
    assert!(!format!("{provider:?}").contains("ACCESS"));
    let resolved = provider
        .resolve("approved".into(), PROVIDER.into())
        .await
        .unwrap();
    assert!(!format!("{resolved:?}").contains("ACCESS"));
    let values = resolved.into_values();
    assert_eq!(values.len(), 1);
    let text = &values[CARRIER];
    for secret in ["NEVER-COPY-REFRESH", "NEVER-COPY-OTHER", "PRIVATE-ACCOUNT"] {
        assert!(!text.contains(secret));
    }
    let lease: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(lease["refresh"], "");
    assert_eq!(lease["access"], "SYNTHETIC-ACCESS");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    assert!(
        provider
            .resolve("wrong".into(), PROVIDER.into())
            .await
            .is_err()
    );
    assert!(
        provider
            .resolve("approved".into(), "openai".into())
            .await
            .is_err()
    );
}
#[tokio::test]
async fn expired_malformed_public_symlink_and_hardlinked_sources_fail_without_refresh() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("auth.json");
    let provider = FileAccessProvider::new("approved".into(), path.clone()).unwrap();
    assert!(
        provider
            .resolve("approved".into(), PROVIDER.into())
            .await
            .is_err()
    );
    for bytes in[b"PRIVATE malformed".to_vec(),serde_json::to_vec(&serde_json::json!({"openai-codex":{"type":"oauth","access":"PRIVATE expired","refresh":"NEVER-USE","expires":1}})).unwrap()]{fs::write(&path,&bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o600)).unwrap();let error=provider.resolve("approved".into(),PROVIDER.into()).await.unwrap_err();assert!(!error.contains("PRIVATE"));assert_eq!(fs::read(&path).unwrap(),bytes);}
    source(&path, expiry());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        provider
            .resolve("approved".into(), PROVIDER.into())
            .await
            .is_err()
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&path, root.path().join("hardlink")).unwrap();
    assert!(
        provider
            .resolve("approved".into(), PROVIDER.into())
            .await
            .is_err()
    );
    fs::remove_file(root.path().join("hardlink")).unwrap();
    fs::rename(&path, root.path().join("actual")).unwrap();
    symlink(root.path().join("actual"), &path).unwrap();
    assert!(
        provider
            .resolve("approved".into(), PROVIDER.into())
            .await
            .is_err()
    );
}
#[tokio::test]
async fn subscription_source_rejects_symlinks_in_every_ancestor_without_modifying_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let real = root.join("real");
    fs::create_dir_all(real.join("parent")).unwrap();
    let original = real.join("parent/auth.json");
    source(&original, expiry());
    let before = fs::read(&original).unwrap();
    symlink(&real, root.join("ancestor-link")).unwrap();
    symlink(real.join("parent"), real.join("parent-link")).unwrap();
    for path in [
        root.join("ancestor-link/parent/auth.json"),
        real.join("parent-link/auth.json"),
        real.join("parent/../parent/auth.json"),
    ] {
        let provider = FileAccessProvider::new("approved".into(), path).unwrap();
        let error = provider
            .resolve("approved".into(), PROVIDER.into())
            .await
            .unwrap_err();
        assert!(!error.contains("SYNTHETIC"));
        assert!(!error.contains("NEVER-COPY"));
    }
    assert_eq!(fs::read(&original).unwrap(), before);
}
#[tokio::test]
async fn low_oauth_profile_materializes_only_access_enforces_policy_and_scrubs_at_host_close() {
    let mut t = fixture::Live::with_hook(
        |_, _| {
            (
                Workflow {
                    id: "oauth".into(),
                    entry: "work".into(),
                    nodes: vec![
                        Node::Agent {
                            id: "work".into(),
                            agent: "coordinator".into(),
                            outcomes: vec!["done".into()],
                            context: Context::Proposal,
                            session: SessionPolicy::Fresh,
                        },
                        Node::Terminal {
                            id: "done".into(),
                            label: "Done".into(),
                            result: TerminalResult::Succeeded,
                        },
                    ],
                    routes: vec![Route {
                        source: "work".into(),
                        outcome: "done".into(),
                        target: "done".into(),
                        max_traversals: None,
                        limit_scope: None,
                        on_limit: None,
                    }],
                    max_runtime_seconds: None,
                    count_human_wait: false,
                    on_runtime_limit: None,
                    triggers: vec![],
                    backlog: None,
                },
                FakeContexts::default(),
            )
        },
        Options::default(),
        1024,
        |scope| {
            scope.oauth_low.store(true, Ordering::SeqCst);
            source(&scope.root.join("source-auth.json"), expiry());
        },
    )
    .await;
    t.completed().await;
    let snapshot = t.journal.snapshot().await.unwrap();
    let record = snapshot.operations.values().next().unwrap();
    assert_eq!(record.launch.profile, OAUTH_LOW_PROFILE);
    assert!(matches!(record.stage, OperationStage::Completed { .. }));
    let path = record.pi_session.as_ref().unwrap().plan.layout().agent;
    let auth = fs::read(path.join("auth.json")).unwrap();
    let auth: serde_json::Value = serde_json::from_slice(&auth).unwrap();
    assert_eq!(auth.as_object().unwrap().len(), 1);
    assert_eq!(auth[PROVIDER]["refresh"], "");
    let models: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("models.json")).unwrap()).unwrap();
    assert_eq!(
        models["providers"][PROVIDER]["modelOverrides"]["model"]["maxTokens"],
        512
    );
    let serialized = serde_json::to_string(&snapshot.operations).unwrap();
    for secret in ["SYNTHETIC-ACCESS", "NEVER-COPY-REFRESH", "NEVER-COPY-OTHER"] {
        assert!(!serialized.contains(secret));
    }
    t.handle.shutdown().await.unwrap();
    t.task.take().unwrap().await.unwrap().unwrap();
    let service = t.owner.take().unwrap().close().await.unwrap();
    assert!(service.uncertain.is_empty());
    assert!(t.pi.close().await.unwrap().is_empty());
    assert_eq!(fs::read(path.join("auth.json")).unwrap(), b"{}");
    assert!(
        String::from_utf8(fs::read(t.scope.root.join("source-auth.json")).unwrap())
            .unwrap()
            .contains("NEVER-COPY-REFRESH")
    );
    assert!(t.command.close().await.unwrap().is_empty());
    t.closed.wait().await.unwrap();
    drop(t.handle);
    drop(t.port);
    drop(t.prepared);
    drop(t.pi);
    drop(t.command);
    std::sync::Arc::try_unwrap(t.journal)
        .ok()
        .unwrap()
        .close()
        .await
        .unwrap();
}
