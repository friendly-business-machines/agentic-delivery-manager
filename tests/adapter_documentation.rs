use agentic_delivery_manager::adapters::profiles::{AdapterRegistry, REQUESTED_TARGETS};
use std::{collections::BTreeSet, path::Path};
#[test]
fn documented_inventory_matches_requested_families_without_claiming_live_support() {
    let doc = include_str!("../docs/execution-adapters.md");
    let rows: Vec<_> = doc
        .lines()
        .filter(|line| {
            REQUESTED_TARGETS
                .iter()
                .any(|t| line.starts_with(&format!("| {} |", t.id)))
        })
        .collect();
    assert_eq!(rows.len(), 10);
    for target in REQUESTED_TARGETS {
        let row = rows
            .iter()
            .find(|row| row.starts_with(&format!("| {} |", target.id)))
            .unwrap();
        assert!(row.contains(target.name));
        if target.id == "pi" {
            assert!(row.contains("Implemented"));
            assert!(row.contains(agentic_delivery_manager::adapters::pi::profile::PROFILE_NAME));
            assert!(row.contains("cancellation uncertified"));
        } else {
            assert!(row.contains("Pending"));
        }
    }
    assert_eq!(rows.iter().collect::<BTreeSet<_>>().len(), 10);
    assert!(!doc.contains("| cursor |"));
    assert_eq!(AdapterRegistry::default().profiles().count(), 0);
    assert!(doc.contains("deployment uncertified"));
    assert!(doc.contains("command adapter and library human gateway are implemented"));
    assert!(doc.contains("not a general process scope"));
}
#[test]
fn ownership_transport_and_shutdown_documentation_match_implemented_boundaries() {
    use agentic_delivery_manager::adapters::{
        recovery::ConnectionPolicy, service::ServiceOptions, transport::TransportOptions,
    };
    let doc = include_str!("../docs/execution-adapters.md");
    let service = ServiceOptions::default();
    let transport = TransportOptions::default();
    let recovery = ConnectionPolicy::default();
    for row in [
        format!(
            "| Service active operations / session registrations | {} / {} |",
            service.max_operations, service.max_sessions
        ),
        format!(
            "| Service ordinary calls / reserved stop calls | {} / {} |",
            service.max_calls, service.control_calls
        ),
        format!(
            "| Service receipt relays / retained identities | {} / {} |",
            service.max_relays, "100,000"
        ),
        format!(
            "| Service shutdown grace | {} seconds |",
            service.shutdown_grace.as_secs()
        ),
        format!(
            "| RPC events / ordinary requests / reserved controls | {} / {} / {} |",
            transport.events, transport.requests, transport.controls
        ),
        format!(
            "| RPC request deadline / transport close grace | {} / {} seconds |",
            transport.request_timeout.as_secs(),
            transport.close_grace.as_secs()
        ),
        format!(
            "| Agent connection retries / total setup deadline | at most {} / {} seconds |",
            recovery.max_retries,
            recovery.total_deadline.as_secs()
        ),
    ] {
        assert!(doc.contains(&row), "missing bound documentation {row}");
    }
    assert_eq!(service.max_records, 100_000);
    assert_eq!(transport.record_bytes, 1024 * 1024);
    assert_eq!(transport.diagnostic_bytes, 1024 * 1024);
    for phrase in [
        "not backend\nquiescence",
        "ShutdownReport.uncertain",
        "NeverAdmitted",
        "ProvenUnstarted",
        "pending abort/control",
        "Stop preempts backoff",
        "not conformance certification",
    ] {
        let source = if phrase == "pending abort/control" {
            include_str!("../src/adapters/lifecycle.rs")
        } else {
            doc
        };
        assert!(
            source.contains(phrase),
            "missing ownership boundary {phrase}"
        );
    }
    let example = include_str!("../src/adapters/service.rs");
    for phrase in [
        "controller.shutdown().await",
        "runner.await",
        "service.close().await",
        "local_release.wait().await",
        "report.uncertain",
    ] {
        assert!(example.contains(phrase));
    }
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/protocol/README.md")
            .is_file()
    );
}
#[test]
fn explicit_construction_example_and_host_resource_limits_are_documented_without_live_claims() {
    use agentic_delivery_manager::adapters::{
        environment::EnvironmentLimits, host::DEFAULT_EXECUTABLE_BYTES,
        skills::MaterializationLimits,
    };
    let doc = include_str!("../docs/execution-adapters.md");
    for phrase in [
        "ConfiguredPreparation",
        "LocalIdentityVerifier",
        "birth-time",
        "never runs `--version`",
        "no non-Unix secure writer",
        "literal Unix backslashes",
        "ordinary repository edits",
        "private run",
        "RunStore::inspect",
    ] {
        assert!(
            doc.contains(phrase),
            "missing construction boundary {phrase}"
        );
    }
    let example = include_str!("../examples/explicit_live_preparation.rs");
    for phrase in [
        "ConfiguredPreparation::new",
        "materialize_workflow(",
        "prepare_live(",
        "ServicePort::spawn",
        "Arc<dyn ExecutionScope>",
        "rebind_writer",
        "owner.close",
        "fn main() {}",
    ] {
        assert!(
            example.contains(phrase),
            "missing compiling example boundary {phrase}"
        );
    }
    assert_eq!(DEFAULT_EXECUTABLE_BYTES, 128 * 1024 * 1024);
    let resources = MaterializationLimits::default();
    assert_eq!(
        (
            resources.bytes,
            resources.files,
            resources.entries,
            resources.metadata_bytes
        ),
        (64 * 1024 * 1024, 10_000, 20_000, 4 * 1024 * 1024)
    );
    let env = EnvironmentLimits::default();
    assert_eq!((env.variables, env.bytes), (128, 256 * 1024));
}

#[test]
fn deployment_smoke_disposition_is_not_a_fixture_pass_or_implicit_model_opt_in() {
    let doc = include_str!("../docs/pi-profile-smoke.md");
    for phrase in [
        "Real subscription completion observed",
        "cancellation inconclusive",
        "no further calls authorized",
        "three original prompt admissions used",
        "No installation or image pull",
        "explicit opt-in example",
        "inconclusive",
        "27-case",
    ] {
        let source = if phrase == "27-case" {
            include_str!("../docs/adapter-scenario-coverage.md")
        } else {
            doc
        };
        assert!(source.contains(phrase), "missing smoke boundary {phrase}");
    }
    assert!(doc.contains("pidfd no-fork/no-tools"));
    assert!(doc.contains("not that provider"));
    assert!(doc.contains("never another initial prompt"));
    assert!(doc.contains("release journal owners last"));
}
#[test]
fn public_contract_documentation_preserves_authority_and_scope_boundaries() {
    let doc = include_str!("../docs/execution-adapters.md");
    for required in [
        "There is no default execution-scope provider",
        "future admission",
        "cancelled client futures",
        "recycled PID",
        "explicit opt-in",
    ] {
        assert!(
            doc.contains(required),
            "missing contract documentation: {required}"
        );
    }
    assert!(doc.contains("does not itself authorize"));
    assert!(doc.contains("not serializable"));
    assert!(
        doc.contains(
            "Structural\nvalidation continues accepting other nonempty harness identifiers"
        )
    );
    assert!(doc.contains("legacy format 1 remains\nreadable"));
    assert!(doc.contains("explicit atomic migration"));
    assert!(doc.contains("Completion queueing is not acknowledgement"));
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs/roadmap.md")
            .is_file()
    );
}
