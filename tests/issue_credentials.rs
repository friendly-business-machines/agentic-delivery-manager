use agentic_delivery_manager::{issues::*, load_factory};
use std::{collections::VecDeque, path::Path, process::Command, sync::Mutex};

struct RotatingCredentials(Mutex<VecDeque<String>>);
impl CredentialPort for RotatingCredentials {
    fn resolve(&self, reference: &CredentialReference) -> Result<Secret, CredentialError> {
        assert_eq!(reference.name(), "ADM_GITHUB_TOKEN");
        Secret::new(self.0.lock().unwrap().pop_front().unwrap())
    }
}
#[test]
fn rotation_resolves_only_frozen_references_without_changing_snapshots_or_destinations() {
    let factory = load_factory(Path::new("examples/issue-workflow")).unwrap();
    let before = factory.canonical_bytes().unwrap();
    let port = RotatingCredentials(Mutex::new(VecDeque::from([
        "test-token-first-012345".into(),
        "test-token-second-678901".into(),
    ])));
    for expected in ["test-token-first-012345", "test-token-second-678901"] {
        let secret = resolve_credentials(&factory.issue_trackers["primary"], &port)
            .unwrap()
            .unwrap();
        assert!(secret.expose() == expected, "wrong rotated credential");
        assert!(!format!("{secret:?} {secret}").contains(expected));
        assert!(
            !String::from_utf8(before.clone())
                .unwrap()
                .contains(expected)
        );
        assert_eq!(factory.canonical_bytes().unwrap(), before);
    }
}
#[test]
fn missing_or_invalid_credentials_cannot_supply_transport_authentication() {
    let reference = CredentialReference::environment("ADM_GITHUB_TOKEN").unwrap();
    let error = NoCredentials.resolve(&reference).unwrap_err();
    assert_eq!(error.kind, CredentialErrorKind::NotConfigured);
    for value in [
        "",
        " ",
        "key\r\nInjected: header",
        "key\0value",
        " leading",
        "trailing ",
    ] {
        let error = Secret::new(value.into()).unwrap_err();
        assert_eq!(error.kind, CredentialErrorKind::InvalidValue);
        assert!(!error.to_string().contains("Injected"));
    }
    for name in [
        "",
        "9TOKEN",
        "$TOKEN",
        "not-a-reference",
        "DO_NOT_ECHO\nSECRET",
    ] {
        let error = CredentialReference::environment(name).unwrap_err();
        assert_eq!(error.kind, CredentialErrorKind::InvalidReference);
        assert!(!error.to_string().contains("DO_NOT_ECHO"));
    }
    let connection = TrackerConnection::Github {
        api_base: "https://api.github.com".into(),
        repository: "example/project".into(),
        credential_env: "ADM_GITHUB_TOKEN".into(),
    };
    assert!(resolve_credentials(&connection, &NoCredentials).is_err());
    let local = TrackerConnection::Beads {
        root: ".".into(),
        executable: None,
    };
    assert!(
        resolve_credentials(&local, &NoCredentials)
            .unwrap()
            .is_none()
    );
}
#[test]
fn raw_requests_containing_credentials_are_rejected_not_silently_rewritten() {
    let secret = Secret::new("test-private-credential-012345".into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    let mut request = IssueRequest {
        schema_version: 1,
        connection: "primary".into(),
        action: IssueAction::Create {
            fields: CreateFields {
                title: "Ordinary title".into(),
                description: None,
                status: None,
                labels: vec![],
                assignees: vec![],
                provider_fields: Default::default(),
            },
        },
    };
    redactor.check_request(&request).unwrap();
    if let IssueAction::Create { fields } = &mut request.action {
        fields.description = Some(secret.expose().into());
    }
    let original = request.clone();
    let error = redactor.check_request(&request).unwrap_err();
    assert!(!error.contains(secret.expose()));
    assert_eq!(request, original);
}
#[test]
fn provider_echoes_are_removed_from_typed_results_diagnostics_and_debug_without_raw_dumps() {
    let long = Secret::new("test-token-long-0123456789".into()).unwrap();
    let prefix = Secret::new("test-token-long".into()).unwrap();
    let redactor = CredentialRedactor::new([&prefix, &long]);
    let result = IssueResult {
        schema_version: 1,
        operation: Operation::Create,
        outcome: Outcome::Failed,
        data: ResultData::None,
        error: Some(IssueError {
            kind: ErrorKind::Permission,
            code: Some(long.expose().into()),
            message: format!("provider echoed {} and {}", long.expose(), prefix.expose()),
        }),
    };
    let safe = redactor.result(&result).unwrap();
    assert!(safe.redacted());
    safe.result().validate().unwrap();
    for text in [
        serde_json::to_string(safe.result()).unwrap(),
        format!("{safe:?} {redactor:?}"),
    ] {
        assert!(!text.contains(long.expose()));
        assert!(!text.contains(prefix.expose()));
    }
    assert_eq!(
        safe.result().error.as_ref().unwrap().message,
        "provider echoed [REDACTED] and [REDACTED]"
    );
    let ordinary = IssueResult {
        error: Some(IssueError {
            kind: ErrorKind::Permission,
            code: None,
            message: "safe diagnostic".into(),
        }),
        ..result
    };
    assert!(!redactor.result(&ordinary).unwrap().redacted());
}
#[test]
fn structured_native_data_is_scrubbed_too_and_invalid_evidence_cannot_be_sealed() {
    let secret = Secret::new("native-echoed-credential-012345".into()).unwrap();
    let redactor = CredentialRedactor::new([&secret]);
    let reference = IssueRef {
        connection: "primary".into(),
        provider: Provider::Github,
        scope: IssueScope::Repository {
            owner: "example".into(),
            repository: "project".into(),
        },
        native: NativeIssueId::Number {
            number: 12,
            api_id: None,
        },
    };
    let result = IssueResult {
        schema_version: 1,
        operation: Operation::Get,
        outcome: Outcome::Succeeded,
        error: None,
        data: ResultData::Issue(Box::new(IssueRecord {
            reference,
            title: "Native response".into(),
            description: Some(secret.expose().into()),
            status: NativeStatus {
                id: None,
                name: Some("open".into()),
            },
            labels: vec![],
            assignees: vec![],
            provider_data: std::collections::BTreeMap::from([(
                secret.expose().into(),
                serde_json::json!(secret.expose()),
            )]),
        })),
    };
    let safe = redactor.result(&result).unwrap();
    assert!(safe.redacted());
    assert!(
        !serde_json::to_string(safe.result())
            .unwrap()
            .contains(secret.expose())
    );
    let mut collision = result.clone();
    if let ResultData::Issue(issue) = &mut collision.data {
        issue
            .provider_data
            .insert("[REDACTED]".into(), serde_json::json!("other native value"));
    }
    assert!(
        redactor
            .result(&collision)
            .unwrap_err()
            .contains("ambiguous")
    );
    let mut wrong = result;
    wrong.operation = Operation::CommentAdd;
    assert!(redactor.result(&wrong).is_err());
}

#[test]
fn environment_reference_child() {
    let Ok(mode) = std::env::var("ADM_ISSUE_CREDENTIAL_CHILD") else {
        return;
    };
    let reference = CredentialReference::environment("ADM_ISSUE_TEST_CREDENTIAL").unwrap();
    let result = EnvironmentCredentials.resolve(&reference);
    match mode.as_str() {
        "first" => assert!(
            result.unwrap().expose() == "test-env-first-012345",
            "unexpected secret"
        ),
        "second" => assert!(
            result.unwrap().expose() == "test-env-second-012345",
            "unexpected secret"
        ),
        "missing" => assert_eq!(result.unwrap_err().kind, CredentialErrorKind::Missing),
        "invalid" => assert_eq!(result.unwrap_err().kind, CredentialErrorKind::InvalidValue),
        _ => panic!("unknown child mode"),
    }
}
#[test]
fn opt_in_environment_resolver_is_tested_in_isolated_processes_without_global_env_mutation() {
    for (mode, value) in [
        ("first", Some("test-env-first-012345")),
        ("second", Some("test-env-second-012345")),
        ("missing", None),
        ("invalid", Some("test-env-invalid\r\nvalue")),
    ] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "environment_reference_child"])
            .env("ADM_ISSUE_CREDENTIAL_CHILD", mode);
        if let Some(value) = value {
            command.env("ADM_ISSUE_TEST_CREDENTIAL", value);
        } else {
            command.env_remove("ADM_ISSUE_TEST_CREDENTIAL");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "credential child failed without exposing its response"
        );
        if let Some(secret) = value {
            assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
            assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
        }
    }
}
