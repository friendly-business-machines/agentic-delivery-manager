use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const CHANGE: &str = "define-factory-configuration";
const CAPABILITIES: [(&str, &str); 2] = [
    ("factory", "factory-configuration"),
    ("workflow", "workflow-definition"),
];

fn scenario_spec_root(root: &Path) -> PathBuf {
    let changes = root.join("openspec/changes");
    let active = changes.join(CHANGE);
    if active.is_dir() {
        return active.join("specs");
    }
    // Keep this first-slice checklist tied to its original delta, not future
    // main-spec revisions or an arbitrary archived change.
    let suffix = format!("-{CHANGE}");
    let archived: Vec<_> = fs::read_dir(changes.join("archive"))
        .expect("scenario specs require the active change or its archive")
        .map(|entry| entry.expect("read archive entry").path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(&suffix))
        })
        .collect();
    assert_eq!(
        archived.len(),
        1,
        "expected exactly one archived {CHANGE}, found {archived:?}"
    );
    archived[0].join("specs")
}

fn spec_scenarios(root: &Path) -> BTreeSet<(String, String)> {
    let specs = scenario_spec_root(root);
    let mut expected = BTreeSet::new();
    for (key, capability) in CAPABILITIES {
        let spec = fs::read_to_string(specs.join(capability).join("spec.md"))
            .expect("scenario specification exists");
        for line in spec.lines() {
            if let Some(name) = line.strip_prefix("#### Scenario: ") {
                expected.insert((key.to_owned(), name.to_owned()));
            }
        }
    }
    expected
}

#[test]
fn all_spec_scenarios_have_existing_test_references() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let checklist = include_str!("../docs/scenario-coverage.md");
    let mut rows = BTreeMap::new();
    for line in checklist
        .lines()
        .filter(|l| l.starts_with("| factory |") || l.starts_with("| workflow |"))
    {
        let cells: Vec<_> = line.split('|').map(str::trim).collect();
        let key = (cells[1].to_owned(), cells[2].to_owned());
        assert!(
            rows.insert(key, cells[3]).is_none(),
            "duplicate checklist row"
        );
        for reference in cells[3].split(", ") {
            let (module, function) = reference
                .split_once("::")
                .expect("test reference module::function");
            let source = fs::read_to_string(root.join(format!("tests/{module}.rs")))
                .expect("referenced test module exists");
            assert!(
                source.contains(&format!("fn {function}(")),
                "missing test {reference}"
            );
        }
    }
    assert_eq!(spec_scenarios(root), rows.keys().cloned().collect());
}

#[test]
fn scenario_coverage_survives_archiving() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let original = scenario_spec_root(root);
    let expected = spec_scenarios(root);
    let fixture = tempfile::TempDir::new().unwrap();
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
    fs::rename(&active, &archived).unwrap();
    // Unrelated archives and later main-spec changes must not replace this
    // change's original scenario set.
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
    assert_eq!(scenario_spec_root(fixture.path()), archived.join("specs"));
    assert_eq!(spec_scenarios(fixture.path()), expected);
}

#[test]
#[should_panic(expected = "expected exactly one archived")]
fn ambiguous_scenario_archives_are_not_silently_selected() {
    let fixture = tempfile::TempDir::new().unwrap();
    for date in ["2030-01-02", "2030-01-03"] {
        fs::create_dir_all(
            fixture
                .path()
                .join(format!("openspec/changes/archive/{date}-{CHANGE}/specs")),
        )
        .unwrap();
    }
    scenario_spec_root(fixture.path());
}

#[test]
fn no_global_allocator_or_evaluation_worker_was_added() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = include_str!("../Cargo.toml");
    for dependency in ["monty-alloc", "monty-pool", "monty-runtime"] {
        assert!(!manifest.contains(dependency));
    }
    for entry in fs::read_dir(root.join("src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(path).unwrap();
            assert!(!text.contains("#[global_allocator]"));
            assert!(!text.contains("Command::new"));
        }
    }
}
