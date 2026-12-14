use agentic_delivery_manager::load_factory;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.insert(path.strip_prefix(root).unwrap().into(), None);
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().into(),
                    Some(fs::read(&path).unwrap()),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}
const CODE: &str = r#"from adm import workflow, issue, terminal, route
names = ['backlog','beads','github','linear','gitlab','gitea']
nodes = []
routes = []
for name in names:
    nodes.append(issue(name,tracker=name,operation='get',target={'context':'proposal'},
                       request_file='requests/' + name + '.json',
                       result_file='handoffs/{run}/{token}/{visit}.json'))
    for outcome in ['succeeded','not_found','unsupported','conflict','failed']:
        routes.append(route(name,outcome,'done'))
# Each issue node must be reachable; join-free sequential routes make all six explicit.
for i in range(5):
    for j in range(5):
        routes[i * 5 + j]['target'] = names[i + 1]
nodes.append(terminal('done','Done','succeeded'))
workflow('offline','backlog',nodes,routes)
"#;
fn project(endpoint: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let manifest = format!(
        r#"schema_version=2
name='offline-trackers'
[issue_trackers.backlog]
provider='backlog_md'
root='missing-backlog-root'
executable='backlog'
[issue_trackers.beads]
provider='beads'
root='missing-beads-root'
executable='bd'
[issue_trackers.github]
provider='github'
api_base='{endpoint}'
repository='example/project'
credential_env='ADM_OFFLINE_GITHUB_TOKEN'
[issue_trackers.linear]
provider='linear'
api_base='{endpoint}'
team='00000000-0000-4000-8000-000000000001'
authentication='api_key'
credential_env='ADM_OFFLINE_LINEAR_TOKEN'
[issue_trackers.gitlab]
provider='gitlab'
api_base='{endpoint}'
project='group/project'
credential_env='ADM_OFFLINE_GITLAB_TOKEN'
[issue_trackers.gitea]
provider='gitea'
api_base='{endpoint}'
repository='example/project'
credential_env='ADM_OFFLINE_GITEA_TOKEN'
"#
    );
    put(root.path(), ".adm/project.toml", &manifest);
    put(root.path(), ".adm/workflows/main.py", CODE);
    root
}
#[test]
fn multiple_named_trackers_resolve_to_their_declared_issue_nodes_without_live_bindings() {
    let root = project("https://invalid.example/api");
    let factory = load_factory(root.path()).unwrap();
    for node in &factory.workflows["offline"].graph.nodes {
        if let agentic_delivery_manager::model::Node::Issue { id, tracker, .. } = node {
            assert_eq!(id, tracker);
            assert!(factory.issue_trackers.contains_key(tracker));
        }
    }
    assert_eq!(factory.workflows["offline"].graph.nodes.len(), 7);
    assert!(!root.path().join("requests").exists());
}

#[cfg(unix)]
#[test]
fn issue_factory_validation_has_no_process_network_or_state_side_effects() {
    for version in [2, 3] {
        check_offline_validation(version);
    }
}

#[cfg(unix)]
fn check_offline_validation(version: u32) {
    use std::os::unix::fs::PermissionsExt;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("https://{}", listener.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let stopped = stop.clone();
    let accepted = calls.clone();
    let thread = thread::spawn(move || {
        while !stopped.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut socket, _)) => {
                    accepted.fetch_add(1, Ordering::SeqCst);
                    let _ =
                        socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(error) => panic!("{error}"),
            }
        }
    });
    let root = project(&endpoint);
    if version == 3 {
        let path = root.path().join(".adm/project.toml");
        let manifest = fs::read_to_string(&path)
            .unwrap()
            .replace("schema_version=2", "schema_version=3");
        fs::write(path, manifest).unwrap();
        let code = CODE.replace("from adm import workflow, issue, terminal, route", "from adm import workflow, issue, terminal, route, manual_trigger, issue_trigger, label")
            .replace("workflow('offline','backlog',nodes,routes)", "workflow('offline','backlog',nodes,routes,triggers=[manual_trigger('operator'),issue_trigger('ready','github',label('ready'))])");
        put(root.path(), ".adm/workflows/main.py", &code);
    }
    let home = tempfile::tempdir().unwrap();
    let guards = tempfile::tempdir().unwrap();
    let sentinel = root.path().join("UNEXPECTED_EXECUTION");
    for program in [
        "bd", "backlog", "git", "gh", "glab", "pi", "sh", "python", "adm", "curl",
    ] {
        let script = guards.path().join(program);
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
    let before_project = tree(root.path());
    let before_home = tree(home.path());
    for args in [
        ["factory", "validate"].as_slice(),
        ["run"].as_slice(),
        ["issue", "get"].as_slice(),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_adm"))
            .current_dir(root.path())
            .env("PATH", guards.path())
            .env("HOME", home.path())
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env_remove("ADM_OFFLINE_GITHUB_TOKEN")
            .env_remove("ADM_OFFLINE_LINEAR_TOKEN")
            .env_remove("ADM_OFFLINE_GITLAB_TOKEN")
            .env_remove("ADM_OFFLINE_GITEA_TOKEN")
            .args(args)
            .output()
            .unwrap();
        if args[0] == "factory" {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        } else {
            assert_eq!(output.status.code(), Some(2));
        }
        assert_eq!(tree(root.path()), before_project);
        assert_eq!(tree(home.path()), before_home);
        assert!(!sentinel.exists());
    }
    stop.store(true, Ordering::SeqCst);
    thread.join().unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "validator contacted an issue API"
    );
}
