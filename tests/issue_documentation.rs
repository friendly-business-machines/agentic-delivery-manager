use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
const CHANGE: &str = "add-issue-tracker-integrations";

fn scenario_root(root: &Path) -> Result<PathBuf, String> {
    let changes = root.join("openspec/changes");
    let active = changes.join(CHANGE).join("specs");
    if active.is_dir() {
        return Ok(active);
    }
    let archive = changes.join("archive");
    let mut matches = Vec::new();
    for entry in fs::read_dir(&archive).map_err(|e| format!("{}: {e}", archive.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("non-UTF-8 archive name")?;
        let Some(prefix) = name.strip_suffix(&format!("-{CHANGE}")) else {
            continue;
        };
        let bytes = prefix.as_bytes();
        let dated = bytes.len() == 10
            && bytes.iter().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    *c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            });
        let specs = entry.path().join("specs");
        if dated && specs.is_dir() {
            matches.push(specs);
        }
    }
    if matches.len() != 1 {
        return Err(format!(
            "expected exactly one archived {CHANGE}, found {matches:?}"
        ));
    }
    Ok(matches.remove(0))
}
fn scenarios(root: &Path) -> BTreeSet<(String, String)> {
    let mut result = BTreeSet::new();
    for entry in fs::read_dir(root).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let name = dir.file_name().unwrap().to_str().unwrap();
        for line in fs::read_to_string(dir.join("spec.md")).unwrap().lines() {
            if let Some(scenario) = line.strip_prefix("#### Scenario: ") {
                assert!(
                    result.insert((name.into(), scenario.into())),
                    "duplicate scenario"
                );
            }
        }
    }
    result
}
fn executable_test(source: &str, name: &str) -> bool {
    let mut test_attribute = false;
    for line in source.lines().map(str::trim) {
        if line == "#[test]" || line.starts_with("#[tokio::test") {
            test_attribute = true;
            continue;
        }
        if line.is_empty() || line.starts_with("//") || line.starts_with("#[") {
            continue;
        }
        if let Some(signature) = line
            .strip_prefix("async fn ")
            .or_else(|| line.strip_prefix("fn "))
            && signature
                .strip_prefix(name)
                .is_some_and(|suffix| suffix.starts_with('('))
        {
            return test_attribute;
        }
        test_attribute = false;
    }
    false
}
#[test]
fn inventory_evidence_requires_a_real_test_attribute_and_not_a_helper_or_comment() {
    assert!(executable_test("#[test]\nfn sample() {}", "sample"));
    assert!(executable_test(
        "#[tokio::test]\nasync fn sample() {}",
        "sample"
    ));
    assert!(!executable_test("fn sample() {}", "sample"));
    assert!(!executable_test("// fn sample() {}", "sample"));
    assert!(!executable_test(
        "#[test]\nfn sample_extra() {}\nfn sample() {}",
        "sample"
    ));
}
#[test]
fn issue_checklist_matches_every_delta_scenario_without_claiming_planned_work_passed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = scenarios(&scenario_root(root).unwrap());
    assert_eq!(expected.len(), 65);
    let doc = fs::read_to_string(root.join("docs/issue-scenario-coverage.md")).unwrap();
    let mut actual = BTreeSet::new();
    for row in doc.lines().filter(|line| line.starts_with("| ")) {
        let cols: Vec<_> = row.trim_matches('|').split('|').map(str::trim).collect();
        if cols[0] == "Capability" || cols[0] == "---" {
            continue;
        }
        assert_eq!(cols.len(), 4);
        assert!(actual.insert((cols[0].to_owned(), cols[1].to_owned())));
        assert_eq!(
            cols[2], "verified",
            "scenario {} is not implemented",
            cols[1]
        );
        let (path, test) = cols[3]
            .trim_matches('`')
            .split_once("::")
            .expect("verified rows name a test");
        assert!(path.starts_with("tests/") && !path.contains(".."));
        if cols[0] == "issue-tracker-operations" && cols[1] == "Local tool or server is missing" {
            assert!(
                path.starts_with("tests/issue_beads_"),
                "the scenario explicitly requires Beads infrastructure-failure evidence"
            );
        }
        let source = fs::read_to_string(root.join(path)).unwrap();
        assert!(
            executable_test(&source, test),
            "missing executable test {test}"
        );
    }
    assert_eq!(expected, actual);
    assert!(doc.contains("Planned rows are not passing implementation coverage"));
    let guide = fs::read_to_string(root.join("docs/issue-tracker-operations.md")).unwrap();
    assert!(guide.contains("first-class declarations"));
    assert!(guide.contains("user configures their harness"));
    assert!(guide.contains("No saved store or factory is silently migrated"));
    let verification = fs::read_to_string(root.join("docs/issue-verification.md")).unwrap();
    for reference in verification
        .split('`')
        .filter(|s| s.starts_with("tests/") && s.contains(".rs::"))
    {
        let (path, test) = reference.split_once("::").unwrap();
        let source = fs::read_to_string(root.join(path)).unwrap();
        assert!(
            executable_test(&source, test),
            "missing verification evidence {reference}"
        );
    }
    for path in [
        "README.md",
        "docs/roadmap.md",
        "docs/factory-configuration.md",
        "docs/workflow-definitions.md",
        "docs/local-run-state.md",
        "docs/delivery-runner.md",
        "docs/issue-provider-support.md",
        "docs/issue-runner-library.md",
        "examples/issue-workflow/README.md",
    ] {
        let text = fs::read_to_string(root.join(path)).unwrap();
        for stale in [
            "live provider adapters remain unimplemented",
            "live provider adapters are unfinished",
            "Direct issue execution and provider adapters are still under implementation",
            "agent runtime",
            "Pi runtime",
        ] {
            assert!(!text.contains(stale), "stale support/terminology in {path}");
        }
    }
}
#[test]
fn issue_inventory_resolves_its_active_change_or_unique_archive_not_unrelated_specs() {
    let temp = tempfile::tempdir().unwrap();
    let changes = temp.path().join("openspec/changes");
    let active = changes.join(CHANGE).join("specs");
    fs::create_dir_all(&active).unwrap();
    fs::create_dir_all(temp.path().join("openspec/specs/issue-tracker-operations")).unwrap();
    fs::create_dir_all(changes.join("archive/2030-01-01-unrelated/specs")).unwrap();
    assert_eq!(scenario_root(temp.path()).unwrap(), active);
    let archive = changes.join(format!("archive/2030-01-01-{CHANGE}"));
    fs::rename(changes.join(CHANGE), &archive).unwrap();
    assert_eq!(scenario_root(temp.path()).unwrap(), archive.join("specs"));
    fs::create_dir_all(changes.join(format!("archive/not-a-date-{CHANGE}/specs"))).unwrap();
    assert_eq!(scenario_root(temp.path()).unwrap(), archive.join("specs"));
    fs::create_dir_all(changes.join(format!("archive/2030-01-02-{CHANGE}/specs"))).unwrap();
    assert!(
        scenario_root(temp.path())
            .unwrap_err()
            .contains("exactly one")
    );
    fs::remove_dir_all(changes.join("archive")).unwrap();
    fs::create_dir_all(changes.join("archive")).unwrap();
    assert!(
        scenario_root(temp.path())
            .unwrap_err()
            .contains("exactly one")
    );
}

#[test]
fn every_documented_issue_journal_boundary_names_an_executable_store_test() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = fs::read_to_string(root.join("docs/local-run-state.md")).unwrap();
    let section = doc
        .split("## Version-2 issue journal")
        .nth(1)
        .unwrap()
        .split("## Writer ownership and inspection")
        .next()
        .unwrap();
    let mut found = 0;
    for reference in section
        .split('`')
        .filter(|s| s.starts_with("tests/") && s.contains(".rs::"))
    {
        let (path, test) = reference.split_once("::").unwrap();
        let source = fs::read_to_string(root.join(path)).unwrap();
        assert!(
            executable_test(&source, test),
            "missing documented executable test {reference}"
        );
        found += 1;
    }
    assert_eq!(found, 16);
    assert!(section.contains("not an independently verified remote"));
    assert!(section.contains("no automatic migration"));
    assert!(section.contains("does not itself write or verify the repository file"));
}

#[test]
fn library_walkthrough_points_to_a_fake_only_executable_first_class_workflow_example() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = fs::read_to_string(root.join("docs/issue-runner-library.md")).unwrap();
    let source = fs::read_to_string(root.join("examples/issue-runner.rs")).unwrap();
    let workflow =
        fs::read_to_string(root.join("examples/issue-workflow/.adm/workflows/review.py")).unwrap();
    assert!(doc.contains("cargo run --example issue-runner"));
    assert!(
        doc.contains("not a production delivery frontend")
            || doc.contains("not** a production delivery frontend")
    );
    for seam in [
        "IssueExecutionMux::new(service.clone(), None)",
        "with_bindings",
        "with_workspace",
        "Control::Choice",
        "reconcile_issue_result",
        "Control::Resume",
    ] {
        assert!(source.contains(seam), "missing documented seam {seam}");
    }
    for forbidden in [
        "std::process",
        "tokio::process",
        "Command::new",
        "std::env::var",
        "EnvironmentCredentials",
    ] {
        assert!(
            !source.contains(forbidden),
            "unexpected live/default capability {forbidden}"
        );
    }
    assert!(workflow.contains("issue("));
    assert!(!workflow.contains("command("));
}
