//! Run against baseline commit 495872c only; all execution uses FakeExecutor.
use agentic_delivery_manager::{
    evaluation::evaluate, load_factory, model::{Limits,SourcedWorkflow},
    validation::validate_workflow, run_store::RunStore,
    runner::{Runner,Options,ports::*,records::*,fakes::*},
};
use std::{collections::BTreeMap,path::{Path,PathBuf},sync::Arc,time::Duration};
#[tokio::main(flavor="current_thread")]
async fn main() {
    let root=PathBuf::from(std::env::args().nth(1).expect("output state root"));
    let code=r#"
from adm import workflow, agent, command, human, terminal, route, fork, join
workflow('legacy-fixture','setup',[
 agent('setup','developer',['go'],context='task',session='reuse_task'),
 command('zero',['NEVER_EXECUTED_ZERO']),command('nonzero',['NEVER_EXECUTED_NONZERO']),
 command('launch',['NEVER_EXECUTED_MISSING']),
 fork('fork',['question','work'],'joined'),
 human('question','Continue?',{'again':'Again','done':'Done'},context='task'),
 agent('work','developer',['done'],context='task',session='reuse_task'),
 join('joined','fork','done'),terminal('done','Done','succeeded')
],[route('setup','go','zero',max_traversals=3),
 route('zero','exited_zero','nonzero'),route('zero','exited_nonzero','nonzero'),route('zero','launch_error','nonzero'),
 route('nonzero','exited_zero','launch'),route('nonzero','exited_nonzero','launch'),route('nonzero','launch_error','launch'),
 route('launch','exited_zero','fork'),route('launch','exited_nonzero','fork'),route('launch','launch_error','fork'),
 route('question','again','joined'),route('question','done','joined'),route('work','done','joined')],max_runtime_seconds=120,count_human_wait=True)
"#;
    let mut factory=load_factory(Path::new("examples/proposal-factory")).unwrap();
    let graph=evaluate("legacy_fixture.py",code,&BTreeMap::new(),&Limits::default()).unwrap();
    let graph=validate_workflow(graph,"legacy_fixture.py",&factory.agents,&Limits::default()).unwrap();
    factory.workflows.clear();factory.workflows.insert(graph.id.clone(),SourcedWorkflow{source:"legacy_fixture.py".into(),graph});
    factory.sources.insert("legacy_fixture.py".into(),code.into());
    let header=FrozenRun::new(factory,"legacy-fixture",RunId::new("legacy").unwrap(),ProposalId::new("proposal").unwrap(),"project","environment").unwrap();
    let store=RunStore::create(&root,header.clone()).await.unwrap();let directory=store.directory().to_owned();let closed=store.closed();
    let fake=FakeExecutor::default();fake.register_run(header.run.clone());
    fake.script("setup",[Evidence::Completed(Completion::Agent{outcome:"go".into()})]);
    fake.script("work",[Evidence::Completed(Completion::Agent{outcome:"done".into()})]);
    for (node,exit) in [("zero",Some(0)),("nonzero",Some(7)),("launch",None)] {fake.script(node,[Evidence::Completed(Completion::Command{exit})]);}
    let contexts=FakeContexts::default();contexts.bind("setup",vec![],Some(TaskId::new("task").unwrap()));
    let clock=ManualClock::default();
    let (mut handle,task)=Runner::spawn(store,Arc::new(fake),Arc::new(contexts),Arc::new(clock.clone()),Options::default()).unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {
        loop {let s=handle.status();assert!(s.problem.is_none(),"{:?}",s.problem);
            if s.ready && s.view.state.questions.len()==1 && s.view.state.visits.values().all(|v|v.question.is_some()) && s.view.state.rounds.values().any(|r|r.arrived.len()==1) {break;}
            handle.changed().await.unwrap();
        }
    }).await.unwrap();
    clock.advance(Duration::from_secs(13)).unwrap();handle.control(Control::Tick).await.unwrap();
    let final_view=handle.shutdown().await.unwrap();task.await.unwrap().unwrap();closed.wait().await.unwrap();
    assert_eq!(final_view.state.runtime.consumed,Duration::from_secs(13));
    assert!(!final_view.state.counters.is_empty());assert!(!final_view.state.sessions.is_empty());
    println!("{}",directory.join("run.sqlite3").display());
}
