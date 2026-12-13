// Run as an example added to an unmodified export of commit 495872cc3f660f547dd78fc70fd9f0c373793154.
// It intentionally uses only the legacy public API and fake ports. See README.md.
use agentic_delivery_manager::{
    evaluation::evaluate,
    load_factory,
    model::{Limits, SourcedWorkflow},
    run_store::RunStore,
    runner::{Handle, Options, Runner, fakes::*, ports::*, records::*},
    validation::validate_workflow,
};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Arc, time::Duration};

const CODE: &str = r#"from adm import workflow, command, human, terminal, route
workflow('legacy-compatibility','before',[
    command('before',['not-executed','before']),
    human('hold','Continue legacy run?',{'continue':'Continue'}),
    command('after',['not-executed','after']),
    terminal('done','Done','succeeded')], [
    route('before','exited_zero','hold'),route('before','exited_nonzero','hold'),route('before','launch_error','hold'),
    route('hold','continue','after'),
    route('after','exited_zero','done'),route('after','exited_nonzero','done'),route('after','launch_error','done')])
"#;
async fn waiting(handle: &mut Handle) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = handle.status();
            assert!(status.problem.is_none(), "{:?}", status.problem);
            if status.ready && !status.view.state.questions.is_empty() { break; }
            handle.changed().await.unwrap();
        }
    }).await.unwrap();
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let out = PathBuf::from(std::env::args_os().nth(1).expect("output directory"));
    fs::create_dir_all(&out).unwrap();
    let mut factory = load_factory(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/proposal-factory")).unwrap();
    fs::write(out.join("factory.canonical.json"), factory.canonical_bytes().unwrap()).unwrap();
    fs::write(out.join("factory.fingerprint"), factory.fingerprint().unwrap()).unwrap();
    let graph = evaluate("legacy_fixture.py", CODE, &BTreeMap::new(), &Limits::default()).unwrap();
    let graph = validate_workflow(graph, "legacy_fixture.py", &factory.agents, &Limits::default()).unwrap();
    factory.workflows = BTreeMap::from([(graph.id.clone(), SourcedWorkflow { source: "legacy_fixture.py".into(), graph })]);
    factory.sources.insert("legacy_fixture.py".into(), CODE.into());
    let header = FrozenRun::new(factory, "legacy-compatibility", RunId::new("legacy-issue-fixture").unwrap(),
        ProposalId::new("legacy-proposal").unwrap(), "legacy-project", "legacy-environment").unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = RunStore::create(root.path(), header.clone()).await.unwrap();
    let directory = store.directory().to_path_buf();
    let closed = store.closed();
    let fake = FakeExecutor::default();
    fake.register_run(header.run.clone());
    fake.script("before", [Evidence::Completed(Completion::Command { exit: Some(0) })]);
    let (mut handle, task) = Runner::spawn(store, Arc::new(fake.clone()), Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()), Options::default()).unwrap();
    waiting(&mut handle).await;
    handle.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
    closed.wait().await.unwrap();
    let view = RunStore::inspect(root.path(), &header.run).await.unwrap();
    let history = RunStore::history(root.path(), &header.run, view.state.revision, 0, 100).await.unwrap();
    fs::write(out.join("frozen-run.json"), serde_json::to_vec(&view.header).unwrap()).unwrap();
    fs::write(out.join("interrupted-state.json"), serde_json::to_vec(&view.state).unwrap()).unwrap();
    fs::write(out.join("history.json"), serde_json::to_vec(&history.visits).unwrap()).unwrap();
    let trace: Vec<_> = fake.starts().iter().map(|req| json!({
        "node": req.node, "visit": req.visit, "operation": req.key.operation,
    })).collect();
    fs::write(out.join("interrupted-trace.json"), serde_json::to_vec(&trace).unwrap()).unwrap();
    fs::copy(directory.join("run.sqlite3"), out.join("run.sqlite3")).unwrap();
    assert_eq!(trace.len(), 1);
    assert_eq!(history.visits.len(), 2);
    assert_eq!(history.visits[0].node, "before");
    assert_eq!(history.visits[0].completion, Some(Completion::Command { exit: Some(0) }));
    assert_eq!(history.visits[1].node, "hold");
    assert!(history.visits[1].completion.is_none());
    assert_eq!(view.state.questions.len(), 1);
    println!("Captured original v1 factory and paused human-wait run: {}", out.display());
}
