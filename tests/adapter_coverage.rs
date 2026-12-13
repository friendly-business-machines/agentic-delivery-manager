//! Change-specific coverage: never substitute future main specifications.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
const CHANGE: &str = "add-execution-adapters";
const CAPS: [(&str, &str, usize); 4] = [
    ("adapters", "execution-adapters", 31),
    ("pi", "pi-harness-integration", 21),
    ("execution", "delivery-execution", 4),
    ("state", "local-run-state", 9),
];
type Scenarios = BTreeSet<(String, String)>;
fn spec_root(root: &Path) -> Result<PathBuf, String> {
    let changes = root.join("openspec/changes");
    let active = changes.join(CHANGE);
    let archive = changes.join("archive");
    let suffix = format!("-{CHANGE}");
    let mut candidates = Vec::new();
    if active.is_dir() {
        candidates.push(active);
    }
    if archive.is_dir() {
        for entry in fs::read_dir(archive).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(&suffix))
                    .is_some_and(|date| {
                        date.len() == 10
                            && date.bytes().enumerate().all(|(i, b)| {
                                if i == 4 || i == 7 {
                                    b == b'-'
                                } else {
                                    b.is_ascii_digit()
                                }
                            })
                    })
            {
                candidates.push(path);
            }
        }
    }
    if candidates.len() != 1 {
        return Err(format!(
            "expected one active or unique dated {CHANGE} archive, found {candidates:?}"
        ));
    }
    Ok(candidates.remove(0).join("specs"))
}
fn scenarios(root: &Path) -> Result<Scenarios, String> {
    let specs = spec_root(root)?;
    let mut result = BTreeSet::new();
    let mut requirements = 0;
    for (key, capability, count) in CAPS {
        let source = fs::read_to_string(specs.join(capability).join("spec.md"))
            .map_err(|e| e.to_string())?;
        let mut found = 0;
        for line in source.lines() {
            if line.starts_with("### Requirement: ") {
                requirements += 1;
            }
            if let Some(name) = line.strip_prefix("#### Scenario: ") {
                if !result.insert((key.into(), name.into())) {
                    return Err("duplicate specification scenario".into());
                }
                found += 1;
            }
        }
        if found != count {
            return Err(format!(
                "{capability}: expected {count} scenarios, found {found}"
            ));
        }
    }
    if requirements != 22 {
        return Err(format!(
            "expected 22 delta requirements, found {requirements}"
        ));
    }
    Ok(result)
}
fn executable(root: &Path, reference: &str) -> Result<(), String> {
    let parts = reference.split("::").collect::<Vec<_>>();
    if parts.len() < 2
        || parts.iter().any(|part| {
            part.is_empty() || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return Err(format!("invalid test reference {reference}"));
    }
    let source = fs::read_to_string(root.join(format!("tests/{}.rs", parts[0])))
        .map_err(|e| e.to_string())?;
    for module in &parts[1..parts.len() - 1] {
        if !source.contains(&format!("mod {module} {{")) {
            return Err(format!("missing test module {reference}"));
        }
    }
    let needle = format!("fn {}(", parts.last().unwrap());
    let positions = source
        .match_indices(&needle)
        .map(|(position, _)| position)
        .collect::<Vec<_>>();
    if positions.len() != 1 {
        return Err(format!("missing or ambiguous test {reference}"));
    }
    let prefix = source[..positions[0]].trim_end();
    let prefix = prefix.strip_suffix("async").unwrap_or(prefix).trim_end();
    let attribute = prefix.lines().last().unwrap_or("").trim();
    let block = prefix.rsplit("\n\n").next().unwrap_or("");
    if block.contains("#[ignore")
        || !(attribute == "#[test]" || attribute.starts_with("#[tokio::test"))
    {
        return Err(format!("not an executable test {reference}"));
    }
    Ok(())
}
fn validate(root: &Path, expected: &Scenarios, doc: &str) -> Result<(), String> {
    let mut rows = BTreeMap::new();
    for line in doc.lines().filter(|line| line.starts_with('|')) {
        let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
        if cells
            .get(1)
            .is_some_and(|key| *key == "Capability" || key.starts_with("---"))
        {
            continue;
        }
        if cells.len() != 5 || !CAPS.iter().any(|(key, _, _)| *key == cells[1]) {
            return Err("malformed/unknown coverage row".into());
        }
        let key = (cells[1].to_owned(), cells[2].to_owned());
        if rows.insert(key, cells[3]).is_some() {
            return Err("duplicate coverage row".into());
        }
        if cells[3].is_empty() {
            return Err("missing test reference".into());
        }
        let mut tests = BTreeSet::new();
        for reference in cells[3].split(", ") {
            if !tests.insert(reference) {
                return Err("duplicate test reference in row".into());
            }
            executable(root, reference)?;
        }
    }
    if rows.keys().cloned().collect::<BTreeSet<_>>() != *expected {
        return Err("missing or extra scenario mappings".into());
    }
    Ok(())
}
#[test]
fn all_sixty_five_adapter_delta_scenarios_have_one_row_of_executable_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = scenarios(root).unwrap();
    assert_eq!(expected.len(), 65);
    let doc = include_str!("../docs/adapter-scenario-coverage.md");
    validate(root, &expected, doc).unwrap();
    for phrase in [
        "deployment uncertified",
        "approved allowance",
        "Linux process coverage",
        "27-case",
        "55-scenario",
    ] {
        assert!(doc.contains(phrase));
    }
}
#[test]
fn duplicate_missing_foreign_and_nonexecutable_mappings_fail() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = scenarios(root).unwrap();
    let doc = include_str!("../docs/adapter-scenario-coverage.md");
    let row = doc
        .lines()
        .find(|line| line.starts_with("| adapters |"))
        .unwrap();
    assert!(
        validate(root, &expected, &format!("{doc}\n{row}"))
            .unwrap_err()
            .contains("duplicate")
    );
    let missing = doc
        .lines()
        .filter(|line| *line != row)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        validate(root, &expected, &missing)
            .unwrap_err()
            .contains("missing")
    );
    let foreign = doc.replace("Pending harness target", "Foreign scenario");
    assert!(validate(root, &expected, &foreign).is_err());
    let reference = row.split('|').nth(3).unwrap().trim();
    for invalid in [
        "adapter_pressure::base",
        "adapter_pressure::not_a_real_test",
        "../escape::test",
        "",
    ] {
        assert!(validate(root, &expected, &doc.replacen(reference, invalid, 1)).is_err());
    }
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir(fixture.path().join("tests")).unwrap();
    fs::write(
        fixture.path().join("tests/ignored.rs"),
        "#[ignore]\n#[test]\nfn ignored() {}\n",
    )
    .unwrap();
    assert!(executable(fixture.path(), "ignored::ignored").is_err());
}
#[test]
fn coverage_survives_a_unique_dated_archive_and_ignores_future_main_specs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let original = spec_root(root).unwrap();
    let expected = scenarios(root).unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let changes = fixture.path().join("openspec/changes");
    let active = changes.join(CHANGE);
    for (_, capability, _) in CAPS {
        let target = active.join("specs").join(capability);
        fs::create_dir_all(&target).unwrap();
        fs::copy(
            original.join(capability).join("spec.md"),
            target.join("spec.md"),
        )
        .unwrap();
    }
    assert_eq!(scenarios(fixture.path()).unwrap(), expected);
    fs::create_dir_all(changes.join("archive")).unwrap();
    let archived = changes.join(format!("archive/2030-01-02-{CHANGE}"));
    fs::rename(active, &archived).unwrap();
    for (_, capability, _) in CAPS {
        let target = fixture.path().join("openspec/specs").join(capability);
        fs::create_dir_all(&target).unwrap();
        fs::write(
            target.join("spec.md"),
            "#### Scenario: Unrelated later main requirement\n",
        )
        .unwrap();
    }
    fs::create_dir_all(changes.join("archive/2030-01-02-unrelated")).unwrap();
    fs::create_dir_all(changes.join(format!("archive/not-a-date-{CHANGE}"))).unwrap();
    assert_eq!(spec_root(fixture.path()).unwrap(), archived.join("specs"));
    assert_eq!(scenarios(fixture.path()).unwrap(), expected);
}
#[test]
fn missing_or_ambiguous_active_and_archive_sources_never_fall_back_to_main_specs() {
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir_all(fixture.path().join("openspec/specs/execution-adapters")).unwrap();
    assert!(spec_root(fixture.path()).is_err());
    let changes = fixture.path().join("openspec/changes");
    let first = changes.join(format!("archive/2030-01-02-{CHANGE}"));
    fs::create_dir_all(&first).unwrap();
    assert!(spec_root(fixture.path()).is_ok());
    let second = changes.join(format!("archive/2030-01-03-{CHANGE}"));
    fs::create_dir_all(&second).unwrap();
    assert!(spec_root(fixture.path()).is_err());
    fs::remove_dir_all(second).unwrap();
    fs::create_dir_all(changes.join(CHANGE)).unwrap();
    assert!(
        spec_root(fixture.path()).is_err(),
        "active plus archive is ambiguous, not a reason to silently repoint coverage"
    );
}
