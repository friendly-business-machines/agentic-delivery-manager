use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
const CHANGE: &str = "add-delivery-runner";
const CAPABILITIES: [(&str, &str); 2] = [
    ("execution", "delivery-execution"),
    ("state", "local-run-state"),
];

fn scenario_spec_root(root: &Path) -> Result<PathBuf, String> {
    let changes = root.join("openspec/changes");
    let active = changes.join(CHANGE);
    if active.is_dir() {
        return Ok(active.join("specs"));
    }
    let suffix = format!("-{CHANGE}");
    let archived: Vec<_> = fs::read_dir(changes.join("archive"))
        .map_err(|e| e.to_string())?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(&suffix))
                    .is_some_and(|date| {
                        date.len() == 10
                            && date.bytes().enumerate().all(|(i, c)| {
                                if i == 4 || i == 7 {
                                    c == b'-'
                                } else {
                                    c.is_ascii_digit()
                                }
                            })
                    })
        })
        .collect();
    if archived.len() != 1 {
        return Err(format!(
            "expected exactly one archived {CHANGE}, found {archived:?}"
        ));
    }
    Ok(archived[0].join("specs"))
}
fn spec_scenarios(root: &Path) -> BTreeSet<(String, String)> {
    let specs = scenario_spec_root(root).unwrap();
    let mut expected = BTreeSet::new();
    for (key, capability) in CAPABILITIES {
        let spec = fs::read_to_string(specs.join(capability).join("spec.md")).unwrap();
        for name in spec
            .lines()
            .filter_map(|line| line.strip_prefix("#### Scenario: "))
        {
            assert!(
                expected.insert((key.to_owned(), name.to_owned())),
                "duplicate specification scenario"
            );
        }
    }
    expected
}
fn test_exists(root: &Path, reference: &str) {
    let (module, function) = reference
        .split_once("::")
        .expect("test reference module::function");
    let source = fs::read_to_string(root.join(format!("tests/{module}.rs"))).unwrap();
    let position = source
        .find(&format!("fn {function}("))
        .unwrap_or_else(|| panic!("missing test {reference}"));
    let prefix = source[..position].trim_end();
    let prefix = prefix.strip_suffix("async").unwrap_or(prefix).trim_end();
    let attribute = prefix.lines().last().unwrap().trim();
    assert!(
        attribute == "#[test]" || attribute.starts_with("#[tokio::test"),
        "reference is not an executable test: {reference}"
    );
}
#[test]
fn runner_checklist_references_existing_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(root.join("docs/runner-scenario-coverage.md")).unwrap();
    let mut references = 0;
    for line in text.lines().filter(|l| l.starts_with('|')) {
        let cells: Vec<_> = line.split('|').map(str::trim).collect();
        if let Some(tests) = cells.get(3) {
            for reference in tests.split(", ").filter(|s| s.contains("::")) {
                test_exists(root, reference);
                references += 1;
            }
        }
    }
    assert!(references >= 55);
    assert!(root.join("docs/delivery-runner.md").is_file());
    assert!(root.join("docs/local-run-state.md").is_file());
}
#[test]
fn every_runner_delta_scenario_has_exactly_one_checklist_row_with_executable_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut rows = BTreeMap::new();
    for line in include_str!("../docs/runner-scenario-coverage.md")
        .lines()
        .filter(|l| l.starts_with("| execution |") || l.starts_with("| state |"))
    {
        let cells: Vec<_> = line.split('|').map(str::trim).collect();
        assert!(
            rows.insert((cells[1].to_owned(), cells[2].to_owned()), cells[3])
                .is_none(),
            "duplicate checklist row"
        );
        assert!(!cells[3].is_empty());
        for reference in cells[3].split(", ") {
            test_exists(root, reference);
        }
    }
    let expected = spec_scenarios(root);
    assert_eq!(expected.len(), 55);
    assert_eq!(expected, rows.keys().cloned().collect());
}
#[test]
fn runner_coverage_survives_archiving_without_using_future_main_specs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let original = scenario_spec_root(root).unwrap();
    let expected = spec_scenarios(root);
    let fixture = tempfile::tempdir().unwrap();
    let changes = fixture.path().join("openspec/changes");
    let active = changes.join(CHANGE);
    for (_, capability) in CAPABILITIES {
        let destination = active.join("specs").join(capability);
        fs::create_dir_all(&destination).unwrap();
        fs::copy(
            original.join(capability).join("spec.md"),
            destination.join("spec.md"),
        )
        .unwrap();
    }
    assert_eq!(spec_scenarios(fixture.path()), expected);
    fs::create_dir_all(changes.join("archive")).unwrap();
    let archived = changes.join("archive").join(format!("2030-01-02-{CHANGE}"));
    fs::rename(active, &archived).unwrap();
    fs::create_dir_all(changes.join("archive/2030-01-02-unrelated")).unwrap();
    for (_, capability) in CAPABILITIES {
        let main = fixture.path().join("openspec/specs").join(capability);
        fs::create_dir_all(&main).unwrap();
        fs::write(
            main.join("spec.md"),
            "#### Scenario: Later unrelated scenario\n",
        )
        .unwrap();
    }
    assert_eq!(
        scenario_spec_root(fixture.path()).unwrap(),
        archived.join("specs")
    );
    assert_eq!(spec_scenarios(fixture.path()), expected);
}
#[test]
fn runner_and_store_have_no_definition_scheduler_or_production_execution_callbacks() {
    fn check(path: &Path) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let source = fs::read_to_string(&path).unwrap();
                for forbidden in [
                    "std::process",
                    "tokio::process",
                    "Command::new",
                    "std::io::stdin",
                    "tokio::io::stdin",
                    "std::net",
                    "TcpListener",
                    "MontyRun",
                    "evaluation::evaluate",
                    "#[global_allocator]",
                ] {
                    assert!(
                        !source.contains(forbidden),
                        "unexpected production/evaluation callback {forbidden} in {}",
                        path.display()
                    );
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    check(&root.join("src/runner"));
    check(&root.join("src/run_store"));
}

#[test]
fn runner_coverage_refuses_missing_or_ambiguous_delta_archives() {
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir_all(fixture.path().join("openspec/specs/delivery-execution")).unwrap();
    assert!(
        scenario_spec_root(fixture.path()).is_err(),
        "main specs are not a substitute for this delta"
    );
    for date in ["2030-01-02", "2030-01-03"] {
        fs::create_dir_all(
            fixture
                .path()
                .join(format!("openspec/changes/archive/{date}-{CHANGE}/specs")),
        )
        .unwrap();
    }
    assert!(
        scenario_spec_root(fixture.path())
            .unwrap_err()
            .contains("expected exactly one archived")
    );
}
