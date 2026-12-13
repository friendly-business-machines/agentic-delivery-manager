use agentic_delivery_manager::{
    adapters::{
        contracts::Sha256Digest,
        scope::{ScopeReference, ScopedChild},
        transport::*,
    },
    runner::{
        ports::OperationKey,
        records::{OperationId, RunId},
    },
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};
static BINARY: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
pub fn binary() -> &'static Path {
    &BINARY
        .get_or_init(|| {
            let temp = tempfile::tempdir().unwrap();
            let output = temp.path().join(format!(
                "adm-protocol-fixture{}",
                std::env::consts::EXE_SUFFIX
            ));
            let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let compile = std::process::Command::new(rustc)
                .arg("--edition=2024")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protocol/main.rs"))
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert!(
                compile.status.success(),
                "fixture compilation failed: {}",
                String::from_utf8_lossy(&compile.stderr)
            );
            (temp, output)
        })
        .1
}
pub fn attached(options: TransportOptions) -> (RpcPeer, RpcEvents, RpcOwner) {
    attached_mode(options, "")
}
pub fn attached_mode(options: TransportOptions, mode: &str) -> (RpcPeer, RpcEvents, RpcOwner) {
    attached_scope(options, mode, None)
}
pub fn attached_scope(
    options: TransportOptions,
    mode: &str,
    scope: Option<ScopeReference>,
) -> (RpcPeer, RpcEvents, RpcOwner) {
    let child = tokio::process::Command::new(binary())
        .arg(mode)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // This is a controlled std-only child fixture with no descendants. It is NOT
    // a production execution-scope provider or a certification of PID-only proof.
    let scope = scope.unwrap_or_else(|| ScopeReference {
        version: 1,
        instance: "fixture".into(),
        native_generation: format!("fixture-child-{}", child.id().unwrap()),
        operation: OperationKey {
            run: RunId::new("run").unwrap(),
            operation: OperationId::new("operation").unwrap(),
        },
        request_digest: Sha256Digest::bytes(b"protocol-fixture"),
    });
    RpcPeer::attach(ScopedChild { scope, child }, options).unwrap()
}
