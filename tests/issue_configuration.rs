use agentic_delivery_manager::{issues::*, load_factory, model::ResolvedFactory};
use std::{fs, path::Path};

const ALL: &str = r#"
[issue_trackers.local_backlog]
provider = 'backlog_md'
root = 'not-installed/backlog-project'
executable = '/nonexistent/backlog'
[issue_trackers.local_beads]
provider = 'beads'
root = 'not-installed/beads-project'
executable = '/nonexistent/bd'
[issue_trackers.github]
provider = 'github'
api_base = 'https://api.github.com'
repository = 'example/project'
credential_env = 'ADM_MISSING_GITHUB_TOKEN'
[issue_trackers.linear]
provider = 'linear'
api_base = 'https://api.linear.app/graphql'
team = '00000000-0000-4000-8000-000000000001'
authentication = 'api_key'
credential_env = 'ADM_MISSING_LINEAR_TOKEN'
[issue_trackers.gitlab]
provider = 'gitlab'
api_base = 'https://gitlab.example/api/v4'
project = 'group/subgroup/project'
credential_env = 'ADM_MISSING_GITLAB_TOKEN'
[issue_trackers.gitea]
provider = 'gitea'
api_base = 'https://gitea.example/api/v1'
repository = 'example/project'
credential_env = 'ADM_MISSING_GITEA_TOKEN'
"#;
fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn project(version: u32, settings: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    put(
        root.path(),
        ".adm/project.toml",
        &format!("schema_version = {version}\nname = 'issue-fixture'\n{settings}"),
    );
    put(
        root.path(),
        ".adm/workflows/main.py",
        "from adm import workflow, terminal\nworkflow('fixture','done',[terminal('done','Done','succeeded')],[])\n",
    );
    root
}
fn error(settings: &str) -> String {
    let root = project(2, settings);
    load_factory(root.path()).unwrap_err().to_string()
}
#[test]
fn all_six_named_connections_load_offline_without_tools_credentials_or_stores() {
    let root = project(2, ALL);
    let factory = load_factory(root.path()).unwrap();
    assert_eq!(factory.schema_version, 2);
    assert_eq!(factory.issue_trackers.len(), 6);
    for (name, provider) in [
        ("local_backlog", Provider::BacklogMd),
        ("local_beads", Provider::Beads),
        ("github", Provider::Github),
        ("linear", Provider::Linear),
        ("gitlab", Provider::Gitlab),
        ("gitea", Provider::Gitea),
    ] {
        let settings = &factory.issue_trackers[name];
        assert_eq!(settings.provider(), provider);
        settings.validate().unwrap();
    }
    assert!(!root.path().join("not-installed").exists());
    let bytes = factory.canonical_bytes().unwrap();
    let restored: ResolvedFactory = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(factory, restored);
    assert_eq!(
        factory.fingerprint().unwrap(),
        restored.fingerprint().unwrap()
    );
}
#[test]
fn old_factories_remain_valid_and_version_one_rejects_tracker_settings_even_if_empty() {
    let old = project(1, "");
    let factory = load_factory(old.path()).unwrap();
    assert_eq!(factory.schema_version, 1);
    assert!(factory.issue_trackers.is_empty());
    let saved: ResolvedFactory = serde_json::from_slice(include_bytes!(
        "fixtures/issue-legacy-v1/factory.canonical.json"
    ))
    .unwrap();
    assert_eq!(
        saved.fingerprint().unwrap(),
        include_str!("fixtures/issue-legacy-v1/factory.fingerprint")
    );
    assert!(
        !serde_json::to_value(factory)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("issue_trackers")
    );
    for settings in ["issue_trackers = {}", ALL] {
        let root = project(1, settings);
        assert!(
            load_factory(root.path())
                .unwrap_err()
                .to_string()
                .contains("require schema_version = 2")
        );
    }
    let empty = project(2, "");
    let factory = load_factory(empty.path()).unwrap();
    assert!(factory.issue_trackers.is_empty());
    assert_eq!(
        serde_json::to_value(factory).unwrap()["issue_trackers"],
        serde_json::json!({})
    );
}
#[test]
fn missing_mistyped_or_unsupported_manifest_version_fails_before_workflow_python_is_evaluated() {
    for version in [
        "",
        "schema_version = '2'\n",
        "schema_version = 2.5\n",
        "schema_version = 99\n",
        "schema_version = -1\n",
    ] {
        let root = project(2, "");
        put(
            root.path(),
            ".adm/project.toml",
            &format!("{version}name='invalid-version'\n"),
        );
        put(
            root.path(),
            ".adm/workflows/fixture.py",
            "raise Exception('WORKFLOW_PYTHON_MUST_NOT_RUN')",
        );
        let error = load_factory(root.path()).unwrap_err().to_string();
        assert!(error.contains(".adm/project.toml"));
        assert!(!error.contains("WORKFLOW_PYTHON_MUST_NOT_RUN"));
    }
}
#[test]
fn connection_settings_are_frozen_and_fingerprinted_not_live_manifest_references() {
    let root = project(2, ALL);
    let first = load_factory(root.path()).unwrap();
    let before = first.canonical_bytes().unwrap();
    let changed = ALL
        .replace("example/project", "example/changed")
        .replace("https://api.github.com", "https://github.example/api/v3");
    put(
        root.path(),
        ".adm/project.toml",
        &format!("schema_version = 2\nname = 'issue-fixture'\n{changed}"),
    );
    let second = load_factory(root.path()).unwrap();
    assert_eq!(first.canonical_bytes().unwrap(), before);
    assert_ne!(first.fingerprint().unwrap(), second.fingerprint().unwrap());
    assert!(
        matches!(&first.issue_trackers["github"], TrackerConnection::Github { repository, api_base, .. }
        if repository == "example/project" && api_base == "https://api.github.com")
    );
}
#[test]
fn invalid_provider_keys_aliases_and_inline_credentials_fail_without_secret_diagnostics() {
    for settings in [
        "[issue_trackers.primary]\nprovider='unknown'\n",
        "[issue_trackers.primary]\nprovider='beads'\nroot='.'\nheaders={}\n",
        "[issue_trackers.primary]\nprovider='beads'\nroot='.'\nargv=['bd']\n",
        "[issue_trackers.'bad.name']\nprovider='beads'\nroot='.'\n",
        "[issue_trackers.primary]\nprovider='github'\napi_base='https://api.github.com'\nrepository='owner/repo'\ncredential_env='TOKEN'\ntoken='DO_NOT_ECHO_SECRET'\n",
        "[issue_trackers.primary]\nprovider='github'\napi_base='https://user:DO_NOT_ECHO_SECRET@api.github.com'\nrepository='owner/repo'\ncredential_env='TOKEN'\n",
    ] {
        let message = error(settings);
        assert!(message.contains(".adm/project.toml"), "{message}");
        assert!(!message.contains("DO_NOT_ECHO_SECRET"), "{message}");
    }
}
#[test]
fn ambiguous_or_unsafe_scopes_and_credentials_are_rejected_without_probing() {
    let github = |base: &str, repo: &str, credential: &str| {
        format!(
            "[issue_trackers.primary]\nprovider='github'\napi_base='{base}'\nrepository='{repo}'\ncredential_env='{credential}'\n"
        )
    };
    for base in [
        "http://api.example",
        "https://api.example?token=hidden",
        "https://api.example/#frag",
        "api.example",
        " https://api.example",
    ] {
        assert!(error(&github(base, "owner/repo", "TOKEN")).contains("api_base"));
    }
    for repo in [
        "",
        "owner",
        "owner/repo/extra",
        "owner/..",
        "owner/%2frepo",
        "owner/repo?x=1",
    ] {
        assert!(error(&github("https://api.example", repo, "TOKEN")).contains("repository"));
    }
    for credential in ["", "9TOKEN", "$TOKEN", "token-with-hyphens", "token value"] {
        assert!(
            error(&github("https://api.example", "owner/repo", credential))
                .contains("credential_env")
        );
    }
    for root in [
        "",
        "../other",
        "/outside",
        "nested/../../outside",
        "C:\\outside",
        "nested/{task}",
    ] {
        let settings = format!("[issue_trackers.primary]\nprovider='beads'\nroot='{root}'\n");
        assert!(error(&settings).contains("local root"));
    }
    for team in ["team-name", "", "00000000-0000-4000-8000-00000000000Z"] {
        assert!(error(&format!("[issue_trackers.primary]\nprovider='linear'\napi_base='https://api.linear.app/graphql'\nteam='{team}'\nauthentication='api_key'\ncredential_env='TOKEN'\n")).contains("UUID"));
    }
    for project in ["0", "bare-project", "group/../project", "group/%2fproject"] {
        assert!(error(&format!("[issue_trackers.primary]\nprovider='gitlab'\napi_base='https://gitlab.example/api/v4'\nproject='{project}'\ncredential_env='TOKEN'\n")).contains("GitLab project"));
    }
}
#[test]
fn numeric_gitlab_projects_and_linear_bearer_mode_remain_explicit() {
    let root = project(
        2,
        &ALL.replace("group/subgroup/project", "123")
            .replace("authentication = 'api_key'", "authentication = 'bearer'"),
    );
    let factory = load_factory(root.path()).unwrap();
    assert!(matches!(
        &factory.issue_trackers["linear"],
        TrackerConnection::Linear {
            authentication: LinearAuthentication::Bearer,
            ..
        }
    ));
    assert!(
        matches!(&factory.issue_trackers["gitlab"], TrackerConnection::Gitlab { project, .. } if project == "123")
    );
}
