use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
fn change(root: &Path) -> PathBuf {
    let active = root.join("openspec/changes/add-factory-workflow-triggers");
    if active.is_dir() {
        return active;
    }
    let matches: Vec<_> = fs::read_dir(root.join("openspec/changes/archive"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-add-factory-workflow-triggers")
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one archived trigger change"
    );
    matches[0].clone()
}
#[test]
fn all_delta_scenarios_have_real_executable_references_and_archive_safe_coverage() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let document = fs::read_to_string(root.join("docs/trigger-scenario-coverage.md")).unwrap();
    let mut references = BTreeMap::new();
    let mut mapped = BTreeMap::new();
    for line in document.lines().filter(|line| line.starts_with("| ")) {
        let cells: Vec<_> = line.split('|').map(str::trim).collect();
        if cells.len() != 4 {
            continue;
        }
        if cells[2].starts_with("`tests/") {
            let reference = cells[2].trim_matches('`');
            let (path, name) = reference.split_once("::").unwrap();
            let source = fs::read_to_string(root.join(path)).unwrap();
            assert!(
                source.contains(&format!("fn {name}(")),
                "missing executable reference {reference}"
            );
            assert!(
                references
                    .insert(cells[1].to_owned(), reference.to_owned())
                    .is_none()
            );
        } else if !matches!(cells[1], "Scenario" | "ID" | "---") {
            let checks: Vec<_> = cells[2]
                .split(',')
                .map(str::trim)
                .map(str::to_owned)
                .collect();
            assert!(mapped.insert(cells[1].to_owned(), checks).is_none());
        }
    }
    let mut scenarios = BTreeSet::new();
    let directory = change(root);
    for capability in ["factory-configuration", "workflow-triggers"] {
        let spec =
            fs::read_to_string(directory.join("specs").join(capability).join("spec.md")).unwrap();
        for line in spec.lines() {
            if let Some(name) = line.strip_prefix("#### Scenario: ") {
                assert!(
                    scenarios.insert(name.to_owned()),
                    "duplicate scenario title"
                );
            }
        }
    }
    assert_eq!(scenarios.len(), 40);
    assert_eq!(mapped.keys().cloned().collect::<BTreeSet<_>>(), scenarios);
    for (scenario, checks) in mapped {
        assert!(!checks.is_empty());
        for check in checks {
            assert!(
                references.contains_key(&check),
                "unknown check {check} for {scenario}"
            );
        }
    }
}
