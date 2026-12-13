use agentic_delivery_manager::{model::Limits, sources::capture_factory};
use std::{fs, path::Path};
use tempfile::TempDir;

fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    put(
        dir.path(),
        ".adm/project.toml",
        "schema_version = 1\nname = 'demo'\n",
    );
    put(
        dir.path(),
        ".adm/workflows/delivery.py",
        "{'id': 'delivery'}",
    );
    dir
}
#[test]
fn discovers_without_registry_and_keeps_helpers_separate() {
    let p = project();
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: other\ninstructions: Implement work\n",
    );
    put(
        p.path(),
        ".adm/workflows/lib/helpers.py",
        "def label():\n    return 'ok'\n",
    );
    let first = capture_factory(p.path(), &Limits::default()).unwrap();
    assert_eq!(first.workflow_sources.len(), 1);
    assert!(first.modules.contains_key("lib.helpers"));
    assert!(first.agents["dev"].skills.is_empty());
    put(p.path(), ".adm/workflows/another.py", "{'id': 'another'}");
    assert_eq!(first.workflow_sources.len(), 1);
    assert_eq!(
        capture_factory(p.path(), &Limits::default())
            .unwrap()
            .workflow_sources
            .len(),
        2
    );
}
#[test]
fn directory_overrides_and_prompt_relative_resolution() {
    let p = project();
    put(
        p.path(),
        ".adm/project.toml",
        "schema_version = 1\nname = 'demo'\nagents_dir = 'roles'\nworkflows_dir = 'flows'\n",
    );
    put(p.path(), ".adm/flows/main.py", "{}");
    put(
        p.path(),
        ".adm/roles/reviewer.yaml",
        "id: reviewer\nharness: pi\ninstructions_file: ../prompts/review.md\n",
    );
    put(p.path(), ".adm/prompts/review.md", "Review the work.");
    assert_eq!(
        capture_factory(p.path(), &Limits::default())
            .unwrap()
            .agents["reviewer"]
            .instructions,
        "Review the work."
    );
}
#[test]
fn strict_documents_and_identifiers() {
    for (path, text, expected) in [
        (
            ".adm/project.toml",
            "schema_version = true\nname = 'x'",
            "expected u32",
        ),
        (".adm/project.toml", "name = 'x'\n", "schema_version"),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: 42\ninstructions: Work",
            "string",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions: ''",
            "empty",
        ),
        (
            ".adm/project.toml",
            "schema_version = 999\nname = 'x'",
            "schema_version",
        ),
        (
            ".adm/project.toml",
            "schema_version = 1\nname = 'x'\nname = 'y'",
            "duplicate",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions: good\ninstructions: bad",
            "duplicate",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructionz: bad",
            "unknown",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions: good\ninstructions_file: p.md",
            "exactly one",
        ),
        (
            ".adm/agents/a.yaml",
            "id: ''\nharness: pi\ninstructions: good",
            "empty",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions_file: /outside.md",
            "absolute",
        ),
        (
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions_file: absent.md",
            "No such",
        ),
    ] {
        let p = project();
        put(p.path(), path, text);
        let error = capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string();
        assert!(
            error.to_lowercase().contains(&expected.to_lowercase()),
            "{path}: {error}"
        );
    }
}
#[test]
fn duplicate_agents_and_api_shadowing_fail() {
    let p = project();
    for name in ["a", "b"] {
        put(
            p.path(),
            &format!(".adm/agents/{name}.yaml"),
            "id: same\nharness: pi\ninstructions: x",
        );
    }
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("duplicate agent")
    );
    let p = project();
    put(p.path(), ".adm/workflows/adm.py", "{}");
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
}
fn skill(p: &TempDir) {
    put(
        p.path(),
        ".adm/skills/code-review/SKILL.md",
        "---\nname: code-review\ndescription: Review code\nallowed-tools: shell\n---\nReview carefully.\n",
    );
    put(
        p.path(),
        ".adm/skills/code-review/scripts/check.sh",
        "touch SHOULD_NOT_EXIST",
    );
}
#[test]
fn availability_is_explicit_and_resources_are_captured_not_run() {
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/agents/reviewer.yaml",
        "id: reviewer\nharness: pi\ninstructions: review\nskills: [code-review]",
    );
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: pi\ninstructions: implement",
    );
    let captured = capture_factory(p.path(), &Limits::default()).unwrap();
    assert!(captured.agents["dev"].skills.is_empty());
    assert_eq!(captured.agents["reviewer"].skills, vec!["code-review"]);
    assert_eq!(
        captured.skills["code-review"].files["scripts/check.sh"],
        b"touch SHOULD_NOT_EXIST"
    );
    assert!(!p.path().join("SHOULD_NOT_EXIST").exists());
    put(
        p.path(),
        ".adm/skills/code-review/scripts/check.sh",
        "changed",
    );
    assert_eq!(
        captured.skills["code-review"].files["scripts/check.sh"],
        b"touch SHOULD_NOT_EXIST"
    );
}
#[test]
fn discovering_a_skill_does_not_grant_agent_availability() {
    let p = project();
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: pi\ninstructions: Implement",
    );
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap()
            .skills
            .is_empty()
    );
    skill(&p);
    let captured = capture_factory(p.path(), &Limits::default()).unwrap();
    assert!(captured.agents["dev"].skills.is_empty());
    assert!(captured.skills.is_empty());
    assert!(
        captured
            .sources
            .keys()
            .any(|path| path.ends_with("SKILL.md"))
    );
}

#[cfg(unix)]
#[test]
fn distinct_unix_skill_resource_paths_are_preserved() {
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/agents/a.yaml",
        "id: a\nharness: pi\ninstructions: Work\nskills: [code-review]",
    );
    put(p.path(), ".adm/skills/code-review/assets/a/b.txt", "nested");
    put(
        p.path(),
        r".adm/skills/code-review/assets/a\b.txt",
        "literal",
    );
    let captured = capture_factory(p.path(), &Limits::default()).unwrap();
    let files = &captured.skills["code-review"].files;
    assert_eq!(files["assets/a/b.txt"], b"nested");
    assert_eq!(files[r"assets/a\b.txt"], b"literal");
}

#[cfg(unix)]
#[test]
fn unsupported_source_path_encodings_fail_explicitly() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    for (directory, extension) in [
        (".adm/workflows", "py"),
        (".adm/workflows/lib", "py"),
        (".adm/agents", "yaml"),
        (".adm/skills/code-review/assets", "bin"),
    ] {
        let p = project();
        skill(&p);
        put(
            p.path(),
            ".adm/agents/a.yaml",
            "id: a\nharness: pi\ninstructions: Work\nskills: [code-review]",
        );
        let directory = p.path().join(directory);
        fs::create_dir_all(&directory).unwrap();
        // These two names have the same lossy string representation.
        for byte in [0xfe, 0xff] {
            let mut name = b"source".to_vec();
            name.push(byte);
            name.extend_from_slice(format!(".{extension}").as_bytes());
            fs::write(directory.join(OsString::from_vec(name)), "{}").unwrap();
        }
        let error = capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("UTF-8"), "{directory:?}: {error}");
    }
}

#[cfg(unix)]
#[test]
fn skill_metadata_containment_precedes_parsing_for_every_bundle() {
    use std::os::unix::fs::symlink;
    for selected in [false, true] {
        for invalid_encoding in [false, true] {
            let p = project();
            skill(&p);
            if selected {
                put(
                    p.path(),
                    ".adm/agents/a.yaml",
                    "id: a\nharness: pi\ninstructions: Work\nskills: [code-review]",
                );
            }
            let metadata = p.path().join(".adm/skills/code-review/SKILL.md");
            let outside_bundle = p.path().join("shared.md");
            let bytes = if invalid_encoding {
                vec![0xff]
            } else {
                fs::read(&metadata).unwrap()
            };
            fs::write(&outside_bundle, bytes).unwrap();
            fs::remove_file(&metadata).unwrap();
            symlink(outside_bundle, metadata).unwrap();
            let error = capture_factory(p.path(), &Limits::default())
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("escapes"),
                "selected={selected}, invalid_encoding={invalid_encoding}: {error}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn cached_skill_metadata_still_obeys_the_bundle_boundary() {
    use std::os::unix::fs::symlink;
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/project.toml",
        "schema_version = 1\nname = 'demo'\nagents_dir = 'skills/code-review'\n",
    );
    put(
        p.path(),
        ".adm/skills/code-review/a.yaml",
        "id: a\nharness: pi\ninstructions_file: SKILL.md",
    );
    let metadata = p.path().join(".adm/skills/code-review/SKILL.md");
    let shared = p.path().join("shared.md");
    fs::rename(&metadata, &shared).unwrap();
    symlink(shared, metadata).unwrap();
    let error = capture_factory(p.path(), &Limits::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("escapes"), "{error}");
}

#[test]
fn skill_reference_errors_and_budgets() {
    for refs in ["[absent]", "[code-review, code-review]"] {
        let p = project();
        skill(&p);
        put(
            p.path(),
            ".adm/agents/a.yaml",
            &format!("id: a\nharness: pi\ninstructions: x\nskills: {refs}"),
        );
        assert!(capture_factory(p.path(), &Limits::default()).is_err());
    }
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/agents/a.yaml",
        "id: a\nharness: pi\ninstructions: x\nskills: [code-review]",
    );
    let limits = Limits {
        skill_bytes: 1,
        ..Limits::default()
    };
    assert!(capture_factory(p.path(), &limits).is_err());
    let limits = Limits {
        source_bytes: 1,
        ..Limits::default()
    };
    assert!(capture_factory(p.path(), &limits).is_err());
}
#[test]
fn duplicate_helper_modules_fail_even_when_empty() {
    let p = project();
    put(p.path(), ".adm/workflows/lib/item.py", "");
    put(p.path(), ".adm/workflows/lib/item/__init__.py", "");
    assert!(capture_factory(p.path(), &Limits::default()).is_err());
    fs::remove_file(p.path().join(".adm/workflows/lib/item/__init__.py")).unwrap();
    put(p.path(), ".adm/workflows/lib/item/child.py", "value = 1");
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("duplicate module")
    );
}

#[test]
fn duplicate_and_malformed_skill_metadata() {
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/skills/duplicate/SKILL.md",
        "---\nname: code-review\ndescription: Another\n---\nReview\n",
    );
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("duplicate skill")
    );
    let p = project();
    put(p.path(), ".adm/skills/bad/SKILL.md", "No frontmatter");
    assert!(capture_factory(p.path(), &Limits::default()).is_err());
}
#[cfg(unix)]
#[test]
fn symlink_escapes_cycles_and_skill_boundaries_fail_before_reading() {
    use std::os::unix::fs::symlink;
    let outside = TempDir::new().unwrap();
    put(outside.path(), "secret", "do not read");
    let p = project();
    symlink(
        outside.path().join("secret"),
        p.path().join(".adm/project.toml.link"),
    )
    .unwrap();
    fs::remove_file(p.path().join(".adm/project.toml")).unwrap();
    fs::rename(
        p.path().join(".adm/project.toml.link"),
        p.path().join(".adm/project.toml"),
    )
    .unwrap();
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("escapes")
    );
    let p = project();
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: pi\ninstructions_file: ../prompts/secret.md",
    );
    fs::create_dir_all(p.path().join(".adm/prompts")).unwrap();
    symlink(
        outside.path().join("secret"),
        p.path().join(".adm/prompts/secret.md"),
    )
    .unwrap();
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("escapes")
    );
    let p = project();
    symlink(
        p.path().join(".adm/workflows"),
        p.path().join(".adm/workflows/loop"),
    )
    .unwrap();
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    let p = project();
    skill(&p);
    put(
        p.path(),
        ".adm/agents/a.yaml",
        "id: a\nharness: pi\ninstructions: x\nskills: [code-review]",
    );
    symlink(
        p.path().join(".adm/project.toml"),
        p.path().join(".adm/skills/code-review/escape"),
    )
    .unwrap();
    assert!(
        capture_factory(p.path(), &Limits::default())
            .unwrap_err()
            .to_string()
            .contains("escapes")
    );
}
