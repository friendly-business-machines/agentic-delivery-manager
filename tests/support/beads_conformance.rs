use super::{
    beads,
    conformance::{self, BasicFixture, Step},
};
use agentic_delivery_manager::{
    issues::{process::fake::Script, *},
    runner::{issue_execution::IssueCallOutcome, ports::PortFuture},
};
pub struct Beads(pub beads::Fixture);
fn initial() -> serde_json::Value {
    let mut issue = beads::issue("bd-existing");
    issue["title"] = "Initial native issue".into();
    issue
}
fn created(updated: bool, transitioned: bool) -> serde_json::Value {
    let mut issue = beads::issue("bd-created");
    issue["title"] = if updated {
        conformance::UPDATED_TITLE
    } else {
        conformance::TITLE
    }
    .into();
    issue["description"] = if updated {
        conformance::UPDATED_BODY
    } else {
        conformance::BODY
    }
    .into();
    issue["status"] = if transitioned { "in_progress" } else { "open" }.into();
    issue["labels"] = serde_json::json!([]);
    issue["assignee"] = "".into();
    issue
}
impl BasicFixture for Beads {
    fn provider(&self) -> Provider {
        Provider::Beads
    }
    fn reference(&self, created: bool) -> IssueRef {
        self.0
            .reference(if created { "bd-created" } else { "bd-existing" })
    }
    fn status(&self, transitioned: bool) -> NativeStatus {
        NativeStatus {
            id: None,
            name: Some(if transitioned { "in_progress" } else { "open" }.into()),
        }
    }
    fn arm(&self, step: Step) {
        let f = &self.0;
        f.version();
        match step {
            Step::Capabilities => {}
            Step::Metadata => f.states(),
            Step::EmptyList => f
                .scope
                .push(Script::output(beads::envelope(serde_json::json!([])))),
            Step::List | Step::Search | Step::Get => {
                f.scope
                    .push(Script::output(beads::envelope(serde_json::json!([
                        initial()
                    ]))))
            }
            Step::Create => {
                f.states();
                f.scope
                    .push(Script::output(beads::envelope(created(false, false))));
            }
            Step::Update => {
                f.scope
                    .push(Script::output(beads::envelope(serde_json::json!([
                        created(false, false)
                    ]))));
                f.scope
                    .push(Script::output(beads::envelope(serde_json::json!([
                        created(true, false)
                    ]))));
            }
            Step::Transition => {
                f.states();
                f.scope
                    .push(Script::output(beads::envelope(serde_json::json!([
                        created(true, false)
                    ]))));
                f.scope
                    .push(Script::output(beads::envelope(serde_json::json!([
                        created(true, true)
                    ]))));
            }
        }
    }
    fn execute(&self, action: IssueAction) -> PortFuture<'_, IssueCallOutcome> {
        Box::pin(async move { Ok(self.0.call(action).await) })
    }
}
