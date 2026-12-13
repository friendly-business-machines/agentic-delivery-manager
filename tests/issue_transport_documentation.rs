use agentic_delivery_manager::issues::{
    http::{fake::FakeHttpBackend, *},
    integrations::*,
    process::{fake::FakeProcessScope, *},
    *,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
#[test]
fn documented_transport_defaults_match_executable_limit_objects() {
    let http = HttpLimits::default();
    let native = ProcessLimits::default();
    let integration = IntegrationLimits::default();
    let guide = std::fs::read_to_string("docs/issue-http-transport.md").unwrap();
    for row in [
        format!(
            "| Overall exchange + streamed body deadline | {} seconds |",
            http.call_timeout.as_secs()
        ),
        format!(
            "| DNS/connect/TLS deadline | {} seconds |",
            http.connect_timeout.as_secs()
        ),
        format!(
            "| Encoded request body | {} MiB |",
            http.request_bytes / (1024 * 1024)
        ),
        format!(
            "| Retained response body | {} MiB |",
            http.response_bytes / (1024 * 1024)
        ),
        format!(
            "| Retained response header data | {} KiB / {} fields |",
            http.header_bytes / 1024,
            http.max_headers
        ),
        format!("| Request target | {} bytes |", http.target_bytes),
    ] {
        assert!(guide.contains(&row), "missing {row}");
    }
    let guide = std::fs::read_to_string("docs/issue-native-process.md").unwrap();
    for row in [
        format!(
            "| Queue/cwd/launch/drain/exit/inspection deadline | {} seconds |",
            native.deadline.as_secs()
        ),
        format!(
            "| Cancellation inspection grace | {} seconds |",
            native.cancellation_grace.as_secs()
        ),
        format!("| stdout | {} MiB |", native.stdout_bytes / (1024 * 1024)),
        format!("| stderr | {} KiB |", native.stderr_bytes / 1024),
        format!(
            "| program + argv | {} MiB / {} arguments |",
            native.argument_bytes / (1024 * 1024),
            native.max_arguments
        ),
        format!(
            "| Concurrent or unresolved scope slots | {} |",
            native.workers
        ),
    ] {
        assert!(guide.contains(&row), "missing {row}");
    }
    let guide = std::fs::read_to_string("docs/issue-provider-safety.md").unwrap();
    for row in [
        format!(
            "| Active adapter operations per named connection | {} |",
            integration.per_connection
        ),
        format!(
            "| Native requests per logical operation, including metadata/verification | {} |",
            integration.requests_per_operation
        ),
        format!(
            "| Whole operation, including capacity wait | {} seconds |",
            integration.operation_deadline.as_secs()
        ),
        format!(
            "| Bounded explicit cancellation wait | {} seconds |",
            integration.cancellation_grace.as_secs()
        ),
    ] {
        assert!(guide.contains(&row), "missing {row}");
    }
    for phrase in [
        "distributed",
        "trusted Rust code",
        "No concrete provider adapter",
        "no delay/retry",
    ] {
        assert!(guide.contains(phrase));
    }
}
struct NeverCall(AtomicUsize);
impl TrackerAdapter for NeverCall {
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(
        &'a self,
        _: TrackerContext<'a>,
    ) -> agentic_delivery_manager::runner::ports::PortFuture<
        'a,
        agentic_delivery_manager::runner::issue_execution::IssueCallOutcome,
    > {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { panic!("construction must never call adapter") })
    }
}
#[test]
fn transport_construction_has_no_native_setup_login_initialization_server_or_git_action() {
    let root = tempfile::tempdir().unwrap();
    let native = TrackerConnection::Beads {
        root: "missing-store".into(),
        executable: Some("not-installed-bd".into()),
    };
    let scope = Arc::new(FakeProcessScope::new(Containment::TrackedDescendants, true));
    let _port = NativeProcessPort::new(
        &native,
        cap_std::fs::Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap(),
        NativeEnvironment::new(BTreeMap::new()).unwrap(),
        Some(scope.clone()),
        ProcessLimits::default(),
    )
    .unwrap();
    assert!(scope.calls().is_empty());
    assert!(!root.path().join("missing-store").exists());
    let connection = TrackerConnection::Github {
        api_base: "https://example.invalid/api".into(),
        repository: "owner/repo".into(),
        credential_env: "NOT_RESOLVED".into(),
    };
    let backend = Arc::new(FakeHttpBackend::default());
    let _http = HttpClient::with_backend(
        HttpScope::from_connection("primary", &connection).unwrap(),
        HttpLimits::default(),
        backend.clone(),
    )
    .unwrap();
    assert!(backend.calls().is_empty());
    let adapter = Arc::new(NeverCall(AtomicUsize::new(0)));
    let _registry = TrackerIntegrations::new(
        BTreeMap::from([(
            "primary".into(),
            (connection, adapter.clone() as Arc<dyn TrackerAdapter>),
        )]),
        IntegrationLimits::default(),
    )
    .unwrap();
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
    assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
}
