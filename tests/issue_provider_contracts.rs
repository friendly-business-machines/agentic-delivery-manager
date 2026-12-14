#[path = "support/backlog.rs"]
mod backlog;
#[path = "support/beads.rs"]
pub mod beads;
#[path = "support/beads_conformance.rs"]
mod beads_conformance;
#[path = "support/issue_conformance.rs"]
mod conformance;
#[path = "support/gitea_conformance.rs"]
mod gitea_conformance;
#[path = "support/gitea.rs"]
pub mod gitea_fixture;
#[path = "support/github_conformance.rs"]
mod github_conformance;
#[path = "support/github.rs"]
pub mod github_fixture;
#[path = "support/gitlab_conformance.rs"]
mod gitlab_conformance;
#[path = "support/gitlab.rs"]
pub mod gitlab_fixture;
#[path = "support/linear_conformance.rs"]
mod linear_conformance;
#[path = "support/linear.rs"]
pub mod linear_fixture;
#[path = "support/http_providers.rs"]
pub mod support;
#[path = "support/trigger_provider_reads.rs"]
mod trigger_reads;
use agentic_delivery_manager::{
    issues::{process::fake::Script, *},
    runner::{issue_execution::IssueCallOutcome, ports::PortFuture},
};
pub use backlog::*;
use conformance::{BasicFixture, Step};
struct Backlog(backlog::Fixture);
fn initial() -> serde_json::Value {
    let mut task = backlog::task("TASK-1");
    task["title"] = "Initial native issue".into();
    task["status"] = "To Do".into();
    task
}
fn created(updated: bool, transitioned: bool) -> serde_json::Value {
    let mut task = backlog::task("TASK-12");
    task["title"] = if updated {
        conformance::UPDATED_TITLE
    } else {
        conformance::TITLE
    }
    .into();
    task["description"] = if updated {
        conformance::UPDATED_BODY
    } else {
        conformance::BODY
    }
    .into();
    task["status"] = if transitioned {
        "Review Needed"
    } else {
        "To Do"
    }
    .into();
    task["labels"] = serde_json::json!([]);
    task["assignees"] = serde_json::json!([]);
    task["dependencies"] = serde_json::json!([]);
    task["dependencyGraph"] =
        serde_json::json!({"root":"TASK-12","nodes":[{"id":"TASK-12"}],"edges":[]});
    task
}
fn plain(task: &serde_json::Value) -> String {
    format!(
        "File: /selected/tracker/backlog/tasks/{} - task.md\n\nTask {} - {}\n{}\n",
        task["id"].as_str().unwrap(),
        task["id"].as_str().unwrap(),
        task["title"].as_str().unwrap(),
        "=".repeat(50)
    )
}
impl BasicFixture for Backlog {
    fn provider(&self) -> Provider {
        Provider::BacklogMd
    }
    fn reference(&self, created: bool) -> IssueRef {
        self.0.reference(if created { "TASK-12" } else { "TASK-1" })
    }
    fn status(&self, transitioned: bool) -> NativeStatus {
        NativeStatus {
            id: None,
            name: Some(
                if transitioned {
                    "Review Needed"
                } else {
                    "To Do"
                }
                .into(),
            ),
        }
    }
    fn arm(&self, step: Step) {
        let f = &self.0;
        match step {
   Step::Capabilities|Step::Metadata=>f.scope.push(Script::output("1.57.4")),
   Step::EmptyList=>f.script(&backlog::list(vec![])),
   Step::List=>f.script(&backlog::list(vec![initial()])),
   Step::Search=>f.script(&serde_json::json!({"schemaVersion":1,"kind":"search","results":[{"type":"task","data":initial()}]}).to_string()),
   Step::Get=>f.script(&backlog::view(initial())),
   Step::Create=> {let after=created(false,false);f.scope.push(Script::output("1.57.4"));f.scope.push(Script::output(plain(&after)));f.scope.push(Script::output(backlog::view(after)));},
   Step::Update|Step::Transition=> {let before=created(matches!(step,Step::Transition),false);let after=created(true,matches!(step,Step::Transition));f.scope.push(Script::output("1.57.4"));f.scope.push(Script::output(backlog::view(before)));f.scope.push(Script::output(plain(&after)));f.scope.push(Script::output(backlog::view(after)));}
  }
    }
    fn execute(&self, action: IssueAction) -> PortFuture<'_, IssueCallOutcome> {
        Box::pin(async move { Ok(self.0.call(action).await) })
    }
}
#[tokio::test]
async fn all_six_requested_providers_pass_one_fake_only_native_lifecycle_suite_without_tools_or_live_accounts()
 {
    let fixtures: Vec<Box<dyn BasicFixture>> = vec![
        Box::new(Backlog(backlog::Fixture::new(backlog::SAFE_CONFIG))),
        Box::new(beads_conformance::Beads(beads::Fixture::new())),
        Box::new(github_conformance::Github(github_fixture::fixture())),
        Box::new(linear_conformance::Linear(linear_fixture::fixture(
            LinearAuthentication::ApiKey,
        ))),
        Box::new(gitlab_conformance::fixture(
            "42",
            "https://gitlab.invalid/api/v4",
        )),
        Box::new(gitea_conformance::fixture()),
    ];
    let providers: std::collections::BTreeSet<_> = fixtures.iter().map(|f| f.provider()).collect();
    assert_eq!(
        providers,
        std::collections::BTreeSet::from([
            Provider::BacklogMd,
            Provider::Beads,
            Provider::Github,
            Provider::Linear,
            Provider::Gitlab,
            Provider::Gitea
        ])
    );
    for fixture in fixtures {
        conformance::basic_conformance(fixture.as_ref()).await;
    }
}
#[tokio::test]
async fn gitea_passes_the_same_shared_basic_fixture_with_pinned_version_token_scope_and_explicit_state_change()
 {
    let fixture = gitea_conformance::fixture();
    conformance::basic_conformance(&fixture).await;
    let calls = fixture.0.fake.calls();
    assert_eq!(calls.len(), 18);
    assert!(
        calls
            .iter()
            .all(|c| c.target.as_str().starts_with(gitea_fixture::BASE)
                && c.authentication
                    == agentic_delivery_manager::issues::http::HttpAuthentication::Token
                && c.api_version.is_none())
    );
    let writes: Vec<_> = calls
        .iter()
        .filter(|c| c.method != agentic_delivery_manager::issues::http::HttpMethod::Get)
        .collect();
    assert_eq!(writes.len(), 3);
    let bodies: Vec<serde_json::Value> = writes
        .iter()
        .map(|c| serde_json::from_slice(&c.body).unwrap())
        .collect();
    assert_eq!(bodies[0]["closed"], false);
    assert!(bodies[1].get("state").is_none());
    assert_eq!(bodies[2], serde_json::json!({"state":"closed"}));
}
#[tokio::test]
async fn gitlab_passes_the_same_shared_basic_fixture_for_explicit_hosted_and_self_managed_origins_without_live_tier_claims()
 {
    for (selector, base) in [
        ("42", "https://gitlab.com/api/v4"),
        ("group/sub/repo", "https://gitlab.invalid/root/api/v4"),
    ] {
        let fixture = gitlab_conformance::fixture(selector, base);
        conformance::basic_conformance(&fixture).await;
        let calls = fixture.0.fake.calls();
        assert_eq!(calls.len(), 18);
        assert!(calls.iter().all(|c| c.target.as_str().starts_with(base)
            && c.authentication
                == agentic_delivery_manager::issues::http::HttpAuthentication::PrivateToken));
        let writes: Vec<_> = calls
            .iter()
            .filter(|c| c.method != agentic_delivery_manager::issues::http::HttpMethod::Get)
            .collect();
        assert_eq!(writes.len(), 3);
        let bodies: Vec<serde_json::Value> = writes
            .iter()
            .map(|c| serde_json::from_slice(&c.body).unwrap())
            .collect();
        assert!(bodies[0].get("state_event").is_none());
        assert!(bodies[1].get("state_event").is_none());
        assert_eq!(bodies[2], serde_json::json!({"state_event":"close"}));
    }
}
#[tokio::test]
async fn linear_passes_the_same_shared_basic_fixture_with_native_custom_state_uuids_and_no_mcp_harness_configuration()
 {
    let fixture = linear_conformance::Linear(linear_fixture::fixture(LinearAuthentication::ApiKey));
    conformance::basic_conformance(&fixture).await;
    let calls = fixture.0.fake.calls();
    assert_eq!(calls.len(), 13);
    assert!(
        calls
            .iter()
            .all(|c| c.target.as_str() == "https://linear.invalid/graphql"
                && c.authentication
                    == agentic_delivery_manager::issues::http::HttpAuthentication::ApiKey)
    );
    let bodies: Vec<serde_json::Value> = calls
        .iter()
        .map(|c| serde_json::from_slice(&c.body).unwrap())
        .collect();
    let mutations: Vec<_> = bodies
        .iter()
        .filter(|b| b["query"].as_str().unwrap().starts_with("mutation "))
        .collect();
    assert_eq!(mutations.len(), 3);
    assert_eq!(
        mutations[0]["variables"]["input"]["useDefaultTemplate"],
        false
    );
    assert_eq!(
        mutations[2]["variables"]["input"],
        serde_json::json!({"stateId":"66666666-6666-4666-8666-666666666666"})
    );
    assert!(
        bodies
            .iter()
            .all(|b| !b["query"].as_str().unwrap().contains("mcp")
                && !b["query"].as_str().unwrap().contains("agentSession"))
    );
    assert!(
        bodies
            .iter()
            .all(|b| !serde_json::to_string(b).unwrap().contains(support::TOKEN))
    );
}
#[tokio::test]
async fn github_passes_the_same_shared_basic_fixture_through_fake_http_with_no_gh_login_or_automatic_closure()
 {
    let fixture = github_conformance::Github(github_fixture::fixture());
    conformance::basic_conformance(&fixture).await;
    let calls = fixture.0.fake.calls();
    assert_eq!(calls.len(), 10);
    assert!(calls.iter().all(|c| c.api_version.as_deref()
        == Some(agentic_delivery_manager::issues::github::GITHUB_API_VERSION)
        && c.authentication == agentic_delivery_manager::issues::http::HttpAuthentication::Bearer));
    let writes: Vec<_> = calls
        .iter()
        .filter(|c| c.method != agentic_delivery_manager::issues::http::HttpMethod::Get)
        .collect();
    assert_eq!(writes.len(), 3);
    let bodies: Vec<serde_json::Value> = writes
        .iter()
        .map(|c| serde_json::from_slice(&c.body).unwrap())
        .collect();
    assert!(bodies[0].get("state").is_none());
    assert!(bodies[1].get("state").is_none());
    assert_eq!(bodies[2], serde_json::json!({"state":"closed"}));
    assert!(
        calls.iter().all(|c| !c.target.as_str().contains("/login")
            && !c.target.as_str().contains("/authorizations"))
    );
}
#[tokio::test]
async fn beads_passes_the_same_shared_native_lifecycle_fixture_with_no_installed_bd_or_live_server()
{
    let fixture = beads_conformance::Beads(beads::Fixture::new());
    conformance::basic_conformance(&fixture).await;
    let calls = fixture.0.scope.calls();
    assert_eq!(calls.len(), 21);
    assert!(
        calls
            .iter()
            .all(|c| c.program == "explicit-bd" && c.stdin_closed && !c.inherit_environment)
    );
    assert_eq!(calls.iter().filter(|c| c.args[0] == "create").count(), 1);
    assert_eq!(calls.iter().filter(|c| c.args[0] == "update").count(), 2);
    assert!(calls.iter().all(|c| matches!(
        c.args[0].as_str(),
        "version" | "config" | "list" | "search" | "show" | "create" | "update"
    )));
    assert!(calls.iter().all(|c| c.environment["BEADS_DIR"] == ".beads"));
}
#[tokio::test]
async fn backlog_md_passes_shared_basic_conformance_via_fake_native_transport_without_an_installed_cli()
 {
    let fixture = Backlog(backlog::Fixture::new(backlog::SAFE_CONFIG));
    conformance::basic_conformance(&fixture).await;
    let calls = fixture.0.scope.calls();
    assert_eq!(calls.len(), 21);
    assert!(calls.iter().all(|call| call.program == "explicit-backlog"
        && call.stdin_closed
        && !call.inherit_environment));
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.args.get(1).is_some_and(|v| v == "create"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.args.get(1).is_some_and(|v| v == "edit"))
            .count(),
        2
    );
    assert!(calls.iter().all(|call| {
        call.args == ["--version"]
            || call
                .args
                .first()
                .is_some_and(|v| v == "task" || v == "search")
    }));
}
