use super::{
    conformance::{self, BasicFixture, Step},
    gitlab_fixture::{self, *},
    support::Fixture,
};
use agentic_delivery_manager::{
    issues::*,
    runner::{issue_execution::IssueCallOutcome, ports::PortFuture},
};
pub struct Gitlab(pub Fixture);
fn initial() -> serde_json::Value {
    let mut v = issue(1);
    v["title"] = "Initial native issue".into();
    v
}
fn created(updated: bool, transitioned: bool) -> serde_json::Value {
    let mut v = issue(12);
    v["title"] = if updated {
        conformance::UPDATED_TITLE
    } else {
        conformance::TITLE
    }
    .into();
    v["description"] = if updated {
        conformance::UPDATED_BODY
    } else {
        conformance::BODY
    }
    .into();
    v["state"] = if transitioned { "closed" } else { "opened" }.into();
    v["labels"] = serde_json::json!([]);
    v["assignees"] = serde_json::json!([]);
    v
}
impl BasicFixture for Gitlab {
    fn provider(&self) -> Provider {
        Provider::Gitlab
    }
    fn reference(&self, created: bool) -> IssueRef {
        let n = if created { 12 } else { 1 };
        let mut r = self.0.reference(n);
        r.native = NativeIssueId::Number {
            number: n,
            api_id: Some((9000 + n).to_string()),
        };
        r
    }
    fn status(&self, transitioned: bool) -> NativeStatus {
        NativeStatus {
            id: None,
            name: Some(if transitioned { "closed" } else { "opened" }.into()),
        }
    }
    fn arm(&self, step: Step) {
        let f = &self.0;
        if !matches!(step, Step::Capabilities) {
            project(f);
        }
        match step {
            Step::Capabilities => {}
            Step::Metadata | Step::EmptyList => terminal(f, serde_json::json!([])),
            Step::List | Step::Search => terminal(f, serde_json::json!([initial()])),
            Step::Get => f.json(200, initial()),
            Step::Create => f.json(201, created(false, false)),
            Step::Update => {
                f.json(200, created(false, false));
                f.json(200, created(true, false));
            }
            Step::Transition => {
                f.json(200, created(true, false));
                f.json(200, created(true, true));
            }
        }
    }
    fn execute(&self, action: IssueAction) -> PortFuture<'_, IssueCallOutcome> {
        Box::pin(async move { Ok(self.0.call(action).await) })
    }
}
pub fn fixture(project: &str, base: &str) -> Gitlab {
    Gitlab(gitlab_fixture::fixture(project, base))
}
