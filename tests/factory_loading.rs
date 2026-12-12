use agentic_delivery_manager::{load_factory, load_factory_with_limits, model::Limits};
use std::{fs, path::Path};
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
        "schema_version = 1\nname = 'snapshot'\n",
    );
    put(
        p.path(),
        ".adm/workflows/delivery.py",
        "from adm import workflow, terminal\nworkflow('delivery','done',[terminal('done','Done','succeeded')],[])",
    );
    p
}
#[cfg(unix)]
#[test]
fn distinct_unix_workflow_paths_keep_independent_sources_and_graphs() {
    let p = project();
    for (path, id) in [("a/b.py", "nested"), (r"a\b.py", "literal")] {
        put(
            p.path(),
            &format!(".adm/workflows/{path}"),
            &format!(
                "from adm import workflow, terminal\nworkflow('{id}','done',[terminal('done','Done','succeeded')],[])"
            ),
        );
    }
    let snapshot = load_factory(p.path()).unwrap();
    assert_eq!(snapshot.workflows.len(), 3);
    assert!(snapshot.workflows.contains_key("nested"));
    assert!(snapshot.workflows.contains_key("literal"));
    assert_ne!(
        snapshot.sources[".adm/workflows/a/b.py"],
        snapshot.sources[r".adm/workflows/a\b.py"]
    );
    let fingerprint = snapshot.fingerprint().unwrap();
    put(
        p.path(),
        r".adm/workflows/a\b.py",
        "from adm import workflow, terminal\nworkflow('literal','done',[terminal('done','Changed','succeeded')],[])",
    );
    assert_ne!(
        load_factory(p.path()).unwrap().fingerprint().unwrap(),
        fingerprint
    );
}

#[test]
fn identical_factories_have_stable_fingerprints_without_absolute_roots() {
    let a = project();
    let b = project();
    let x = load_factory(a.path()).unwrap();
    let y = load_factory(b.path()).unwrap();
    assert_eq!(x.canonical_bytes().unwrap(), y.canonical_bytes().unwrap());
    assert_eq!(x.fingerprint().unwrap().len(), 64);
    assert_eq!(x.fingerprint().unwrap(), y.fingerprint().unwrap());
}
#[test]
fn snapshot_owns_prompt_and_skill_bytes_and_ignores_later_edits() {
    let p = project();
    put(p.path(), ".adm/prompts/review.md", "Review carefully");
    put(
        p.path(),
        ".adm/agents/reviewer.yaml",
        "id: reviewer\nharness: other\ninstructions_file: ../prompts/review.md\nskills: [code-review]",
    );
    put(
        p.path(),
        ".adm/skills/code-review/SKILL.md",
        "---\nname: code-review\ndescription: Review\n---\nInspect code\n",
    );
    put(
        p.path(),
        ".adm/skills/code-review/assets/template.txt",
        "original",
    );
    let snapshot = load_factory(p.path()).unwrap();
    let old = snapshot.fingerprint().unwrap();
    put(p.path(), ".adm/prompts/review.md", "Updated prompt");
    assert_ne!(load_factory(p.path()).unwrap().fingerprint().unwrap(), old);
    assert_eq!(snapshot.agents["reviewer"].instructions, "Review carefully");
    put(
        p.path(),
        ".adm/skills/code-review/assets/template.txt",
        "updated asset",
    );
    assert_eq!(
        snapshot.skills["code-review"].files["assets/template.txt"],
        b"original"
    );
    assert_eq!(snapshot.fingerprint().unwrap(), old);
    put(
        p.path(),
        ".adm/workflows/new.py",
        "from adm import workflow, terminal\nworkflow('new','done',[terminal('done','Done','blocked')],[])",
    );
    assert_eq!(snapshot.workflows.len(), 1);
    assert_eq!(load_factory(p.path()).unwrap().workflows.len(), 2);
}
#[test]
fn no_partial_factory_or_duplicate_workflow_is_accepted() {
    let p = project();
    let code = fs::read_to_string(p.path().join(".adm/workflows/delivery.py")).unwrap();
    put(p.path(), ".adm/workflows/duplicate.py", &code);
    assert!(
        load_factory(p.path())
            .unwrap_err()
            .to_string()
            .contains("duplicate workflow")
    );
    put(p.path(), ".adm/workflows/duplicate.py", "def invalid(:");
    assert!(load_factory(p.path()).is_err());
}
#[test]
fn invalid_graph_diagnostics_identify_source_node_and_route() {
    let p = project();
    put(
        p.path(),
        ".adm/workflows/delivery.py",
        "from adm import workflow, human, route\nworkflow('bad','ask',[human('ask','Next?',{'yes':'Yes'})],[route('ask','yes','missing')])",
    );
    let e = load_factory(p.path()).unwrap_err().to_string();
    assert!(e.contains(".adm/workflows/delivery.py"));
    assert!(e.contains("nodes.ask.routes.yes"));
}
#[test]
fn multiple_workflows_share_declared_agents() {
    let p = project();
    put(
        p.path(),
        ".adm/agents/dev.yaml",
        "id: dev\nharness: pi\ninstructions: Implement work",
    );
    for name in ["delivery", "another"] {
        let code = format!(
            "from adm import workflow, agent, terminal, route\nworkflow('{name}','implement',[agent('implement','dev',['ready']),terminal('done','Done','succeeded')],[route('implement','ready','done')])"
        );
        put(p.path(), &format!(".adm/workflows/{name}.py"), &code);
    }
    let f = load_factory(p.path()).unwrap();
    assert_eq!(f.agents.len(), 1);
    assert_eq!(f.workflows.len(), 2);
}

#[test]
fn filesystem_creation_order_does_not_change_the_snapshot() {
    let a = project();
    let b = project();
    for (p, names) in [(&a, ["z", "a"]), (&b, ["a", "z"])] {
        for name in names {
            put(
                p.path(),
                &format!(".adm/agents/{name}.yaml"),
                &format!("id: {name}\nharness: pi\ninstructions: Work"),
            );
        }
    }
    assert_eq!(
        load_factory(a.path()).unwrap().fingerprint().unwrap(),
        load_factory(b.path()).unwrap().fingerprint().unwrap()
    );
}

#[test]
fn custom_limits_and_host_independence() {
    let p = project();
    let limits = Limits {
        nodes: 0,
        ..Limits::default()
    };
    assert!(load_factory_with_limits(p.path(), &limits).is_err());
    assert!(load_factory(p.path()).is_ok());
}
