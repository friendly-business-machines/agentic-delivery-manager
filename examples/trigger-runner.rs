//! Disposable foreground acceptance through real provider builders and fake HTTP.
use agentic_delivery_manager::{
    issues::{
        github::GithubAdapter,
        http::{
            HttpClient, HttpLimits, HttpScope,
            fake::{FakeHttpBackend, Script},
        },
        integrations::*,
        linear::LinearAdapter,
        *,
    },
    load_factory,
    model::ResolvedFactory,
    runner::{
        Options,
        fakes::{FakeContexts, FakeExecutor},
        ports::*,
        records::*,
    },
    triggers::{Backlog, catalog::*, discovery::IntegratedReader, foreground::*},
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};

const TEAM: &str = "00000000-0000-4000-8000-000000000001";
struct Credentials;
impl CredentialPort for Credentials {
    fn resolve(&self, _: &CredentialReference) -> std::result::Result<Secret, CredentialError> {
        Secret::new("disposable-fixture-credential".into())
    }
}
struct Executions;
impl ExecutionFactory for Executions {
    fn prepare<'a>(&'a self, activation: &'a Activation) -> PortFuture<'a, ExecutionSetup> {
        Box::pin(async move {
            let fake = FakeExecutor::default();
            fake.register_run(activation.header.run.clone());
            Ok(ExecutionSetup {
                executor: Arc::new(fake),
                contexts: Arc::new(FakeContexts::default()),
                clock: Arc::new(MonotonicClock::default()),
                options: Options::default(),
            })
        })
    }
}
fn github_issue(n: u64) -> Value {
    json!({"id":9000+n,"number":n,"url":format!("https://api.github.com/repos/example/project/issues/{n}"),"repository_url":"https://api.github.com/repos/example/project","title":"Fake matching issue","body":null,"state":"open","state_reason":null,"labels":[{"id":1,"name":"ready"},{"id":2,"name":"urgent"}],"assignees":[],"locked":false,"html_url":format!("https://github.com/example/project/issues/{n}")})
}
fn linear_issue(n: u64) -> Value {
    json!({"id":format!("00000000-0000-4000-8000-{n:012}"),"identifier":format!("EX-{n}"),"title":"Fake matching issue","description":null,"team":{"id":TEAM},"state":{"id":"00000000-0000-4000-8000-000000000002","name":"Ready","team":{"id":TEAM}},"assignee":null,"labels":{"nodes":[],"pageInfo":{"hasNextPage":false,"endCursor":null}},"parent":null,"priority":0.0,"url":format!("https://linear.app/example/issue/EX-{n}")})
}
fn push(backend: &FakeHttpBackend, value: Value) {
    backend.push(Script::json(200, &value.to_string()));
}
fn snapshot(github: &FakeHttpBackend, linear: &FakeHttpBackend, numbers: &[u64]) {
    let rows: Vec<_> = numbers.iter().map(|n| github_issue(*n)).collect();
    let mut open = rows.clone();
    let mut nonmatching = github_issue(99);
    nonmatching["labels"] = json!([]);
    open.push(nonmatching); // Open alone is not enough.
    push(github, json!(open));
    push(github, json!(rows));
    push(github, json!(rows));
    let rows: Vec<_> = numbers.iter().map(|n| linear_issue(*n)).collect();
    push(
        linear,
        json!({"data":{"issues":{"nodes":rows,"pageInfo":{"hasNextPage":false,"endCursor":null}}}}),
    );
}
fn reader(
    factory: &ResolvedFactory,
    github: Arc<FakeHttpBackend>,
    linear: Arc<FakeHttpBackend>,
) -> std::result::Result<Arc<IntegratedReader>, String> {
    let mut adapters = ConfiguredAdapters::new();
    for (name, backend) in [("github", github), ("linear", linear)] {
        let connection = factory.issue_trackers[name].clone();
        let client = Arc::new(
            HttpClient::with_backend(
                HttpScope::from_connection(name, &connection).map_err(|e| e.to_string())?,
                HttpLimits::default(),
                backend,
            )
            .map_err(|e| e.to_string())?,
        );
        let adapter: Arc<dyn TrackerAdapter> = if name == "github" {
            Arc::new(GithubAdapter::new(client))
        } else {
            Arc::new(LinearAdapter::new(client))
        };
        adapters.insert(name.into(), (connection, adapter));
    }
    let integrations = Arc::new(TrackerIntegrations::new(
        adapters,
        IntegrationLimits::default(),
    )?);
    Ok(Arc::new(
        IntegratedReader::new(integrations, Arc::new(Credentials), 2)
            .map_err(|e| format!("{e:?}"))?,
    ))
}
fn limits() -> ForegroundLimits {
    let mut limits = ForegroundLimits::default();
    limits.polling.interval = Duration::from_secs(3600);
    limits.polling.max_backoff = Duration::from_secs(7200);
    limits
}
async fn poll_snapshot(
    controller: &mut Foreground,
    github: &FakeHttpBackend,
    linear: &FakeHttpBackend,
    numbers: &[u64],
) -> std::result::Result<Vec<String>, String> {
    snapshot(github, linear, numbers);
    controller.poll_now();
    let mut accepted = Vec::new();
    for _ in 0..2 {
        let turn = controller.step().await?;
        if let agentic_delivery_manager::triggers::polling::PollEvent::Degraded { reason, .. } =
            turn.poll
        {
            return Err(format!("fake snapshot degraded: {reason:?}"));
        }
        accepted.extend(turn.accepted);
    }
    Ok(accepted)
}
async fn finish(controller: &mut Foreground, ids: &[String]) -> std::result::Result<(), String> {
    for id in ids {
        if let Some(mut handle) = controller.execution(id) {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !matches!(handle.status().view.state.phase, Phase::Completed { .. }) {
                    handle.changed().await?;
                }
                std::result::Result::<(), String>::Ok(())
            })
            .await
            .map_err(|_| "fake run completion deadline")??;
        }
    }
    controller.step().await?;
    Ok(())
}
#[derive(Debug)]
pub struct Report {
    pub manual: usize,
    pub new_matches: usize,
    pub reentry: usize,
    pub ignored_restart: usize,
    pub included_backlog: usize,
    pub provider_calls: usize,
}
/// All state and transports are disposable; no real account or native tool is used.
pub async fn exercise() -> std::result::Result<Report, String> {
    let root = tempfile::tempdir().map_err(|e| e.to_string())?;
    let catalog_path = root.path().join("catalog");
    let runs = root.path().join("runs");
    let factory = Arc::new(
        load_factory(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/trigger-workflow"))
            .map_err(|e| e.to_string())?,
    );
    let github = Arc::new(FakeHttpBackend::default());
    let linear = Arc::new(FakeHttpBackend::default());
    let reads = reader(&factory, github.clone(), linear.clone())?;
    let catalog = Catalog::initialize(
        &catalog_path,
        "demo-project",
        "demo-environment",
        CatalogLimits::default(),
    )
    .await?;
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &runs,
        reads.clone(),
        Arc::new(Executions),
        limits(),
    )
    .await?;
    assert!(
        poll_snapshot(&mut controller, &github, &linear, &[42])
            .await?
            .is_empty()
    );
    let manual = controller
        .invoke("manual", "operator", "explicit-invocation", None)
        .await?;
    assert_eq!(
        controller
            .invoke("manual", "operator", "explicit-invocation", None)
            .await?
            .id,
        manual.id
    );
    controller.step().await?;
    finish(&mut controller, std::slice::from_ref(&manual.id)).await?;
    let new = poll_snapshot(&mut controller, &github, &linear, &[42, 43]).await?;
    assert_eq!(new.len(), 2);
    finish(&mut controller, &new).await?;
    assert!(
        poll_snapshot(&mut controller, &github, &linear, &[])
            .await?
            .is_empty()
    );
    let reentry = poll_snapshot(&mut controller, &github, &linear, &[42]).await?;
    assert_eq!(reentry.len(), 2);
    finish(&mut controller, &reentry).await?;
    controller.shutdown().await?;
    let catalog = Catalog::open(
        &catalog_path,
        "demo-project",
        "demo-environment",
        CatalogLimits::default(),
    )
    .await?;
    let mut controller = Foreground::start(
        catalog,
        factory.clone(),
        &runs,
        reads.clone(),
        Arc::new(Executions),
        limits(),
    )
    .await?;
    let ignored = poll_snapshot(&mut controller, &github, &linear, &[42, 44]).await?;
    assert!(ignored.is_empty());
    controller.shutdown().await?;
    // A new explicitly chosen factory snapshot changes this session's backlog policy.
    let mut include = (*factory).clone();
    include.trigger_defaults.backlog = Some(Backlog::Include);
    let catalog = Catalog::open(
        &catalog_path,
        "demo-project",
        "demo-environment",
        CatalogLimits::default(),
    )
    .await?;
    let mut controller = Foreground::start(
        catalog,
        Arc::new(include),
        &runs,
        reads,
        Arc::new(Executions),
        limits(),
    )
    .await?;
    let included = poll_snapshot(&mut controller, &github, &linear, &[42, 44]).await?;
    assert_eq!(included.len(), 4);
    finish(&mut controller, &included).await?;
    assert!(
        poll_snapshot(&mut controller, &github, &linear, &[42, 44])
            .await?
            .is_empty()
    );
    controller.shutdown().await?;
    for call in github.calls() {
        assert_eq!(
            call.method,
            agentic_delivery_manager::issues::http::HttpMethod::Get
        );
    }
    for call in linear.calls() {
        let body: Value = serde_json::from_slice(&call.body).map_err(|e| e.to_string())?;
        assert!(!body["query"].as_str().unwrap().contains("mutation"));
    }
    let view = Catalog::inspect(&catalog_path, 100).await?;
    assert!(
        view.activations
            .iter()
            .all(|a| a.phase == ActivationPhase::Finished)
    );
    assert!(
        view.rules
            .iter()
            .all(|r| r.settings.backlog == Backlog::Include
                && r.observations.as_ref().is_some_and(|o| o.initialized))
    );
    Ok(Report {
        manual: 1,
        new_matches: new.len(),
        reentry: reentry.len(),
        ignored_restart: ignored.len(),
        included_backlog: included.len(),
        provider_calls: github.calls().len() + linear.calls().len(),
    })
}
#[cfg(not(test))]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    println!("{:?}", exercise().await.map_err(std::io::Error::other)?);
    Ok(())
}
#[cfg(test)]
#[tokio::test]
async fn fake_foreground_acceptance() {
    let report = exercise().await.unwrap();
    assert_eq!(report.new_matches, 2);
}
