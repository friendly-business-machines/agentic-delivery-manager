use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;
fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn project() -> TempDir {
    let p = TempDir::new().unwrap();
    put(
        p.path(),
        ".adm/project.toml",
        "schema_version = 1\nname = 'cli-test'",
    );
    put(
        p.path(),
        ".adm/workflows/main.py",
        "from adm import workflow, terminal\nworkflow('cli','done',[terminal('done','Done','succeeded')],[])",
    );
    p
}
fn run(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adm"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn current_and_explicit_project_success_without_ancestor_search() {
    let p = project();
    assert!(run(p.path(), &["factory", "validate"]).status.success());
    let other = TempDir::new().unwrap();
    assert!(
        run(
            other.path(),
            &[
                "factory",
                "validate",
                "--project",
                p.path().to_str().unwrap()
            ]
        )
        .status
        .success()
    );
    fs::create_dir(p.path().join("subdirectory")).unwrap();
    let output = run(&p.path().join("subdirectory"), &["factory", "validate"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
#[test]
fn errors_have_sources_and_never_print_success() {
    for code in [
        "def bad(:",
        "from adm import workflow, human, route\nworkflow('bad','ask',[human('ask','Next?',{'yes':'Yes'})],[route('ask','yes','missing')])",
    ] {
        let p = project();
        put(p.path(), ".adm/workflows/main.py", code);
        let out = run(p.path(), &["factory", "validate"]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains(".adm/workflows/main.py")
        );
    }
    let empty = TempDir::new().unwrap();
    assert!(!run(empty.path(), &["factory", "validate"]).status.success());
    let p = project();
    assert_eq!(
        run(p.path(), &["factory", "validate", "--project"])
            .status
            .code(),
        Some(2)
    );
    assert!(run(p.path(), &["--help"]).status.success());
}
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                visit(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().into(), fs::read(&p).unwrap());
            }
        }
    }
    let mut result = BTreeMap::new();
    visit(root, root, &mut result);
    result
}
#[cfg(unix)]
#[test]
fn validation_never_runs_commands_skill_scripts_or_external_adapters() {
    use std::os::unix::fs::PermissionsExt;
    let p = project();
    let guards = TempDir::new().unwrap();
    let sentinel = p.path().join("UNEXPECTED_EXECUTION");
    for name in ["pi", "bd", "git", "sh", "python", "monty", "adm"] {
        let script = guards.path().join(name);
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf bad > '{}'\nexit 99\n",
                sentinel.display()
            ),
        )
        .unwrap();
        fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let command = p.path().join("side-effect.sh");
    fs::write(
        &command,
        format!("#!/bin/sh\nprintf bad > '{}'\n", sentinel.display()),
    )
    .unwrap();
    fs::set_permissions(&command, fs::Permissions::from_mode(0o755)).unwrap();
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: pi\ninstructions: Work\nskills: [guard]",
    );
    put(
        p.path(),
        ".adm/skills/guard/SKILL.md",
        "---\nname: guard\ndescription: Test resources\n---\nInspect work\n",
    );
    put(
        p.path(),
        ".adm/skills/guard/scripts/side-effect.sh",
        &fs::read_to_string(&command).unwrap(),
    );
    let argv = serde_json::to_string(&vec![command.to_str().unwrap()]).unwrap();
    let code = format!(
        "from adm import workflow, command, terminal, route\nprint('FAKE SUCCESS')\nworkflow('sentinel','command',[command('command',{argv}),terminal('done','Done','succeeded')],[route('command','exited_zero','done'),route('command','exited_nonzero','done'),route('command','launch_error','done')])"
    );
    put(p.path(), ".adm/workflows/main.py", &code);
    let before = tree(p.path());
    let output = Command::new(env!("CARGO_BIN_EXE_adm"))
        .current_dir(p.path())
        .env("PATH", guards.path())
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .args(["factory", "validate"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("FAKE SUCCESS"));
    assert!(!sentinel.exists());
    assert_eq!(before, tree(p.path()));
}
