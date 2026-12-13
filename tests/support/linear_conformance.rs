use super::{
    conformance::{self, BasicFixture, Step},
    linear_fixture::{self, *},
    support::Fixture,
};
use agentic_delivery_manager::{
    issues::*,
    runner::{issue_execution::IssueCallOutcome, ports::PortFuture},
};
pub struct Linear(pub Fixture);
const CREATED: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const NEXT_STATE: &str = "66666666-6666-4666-8666-666666666666";
fn initial() -> serde_json::Value {
    let mut v = issue(ISSUE);
    v["title"] = "Initial native issue".into();
    v
}
fn created(updated: bool, transitioned: bool) -> serde_json::Value {
    let mut v = issue(CREATED);
    v["identifier"] = "ADM-13".into();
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
    v["state"]["id"] = if transitioned { NEXT_STATE } else { STATE }.into();
    v["state"]["name"] = if transitioned {
        "Review Ready"
    } else {
        "Needs Context"
    }
    .into();
    v["labels"] = page(serde_json::json!([]), false, None);
    v["assignee"] = serde_json::Value::Null;
    v
}
fn states(f: &Fixture, next: bool) {
    f.json(200,serde_json::json!({"data":{"team":{"id":TEAM,"states":page(serde_json::json!([{"id":if next {NEXT_STATE}else{STATE},"name":if next {"Review Ready"}else{"Needs Context"}}]),false,None)}}}));
}
fn mutation(f: &Fixture, root: &str, value: serde_json::Value) {
    f.json(
        200,
        serde_json::json!({"data":{root:{"success":true,"issue":value}}}),
    );
}
impl BasicFixture for Linear {
    fn provider(&self) -> Provider {
        Provider::Linear
    }
    fn reference(&self, created: bool) -> IssueRef {
        let mut r = linear_fixture::reference(&self.0, if created { CREATED } else { ISSUE });
        if let NativeIssueId::Linear { identifier, .. } = &mut r.native {
            *identifier = Some(if created { "ADM-13" } else { "ADM-12" }.into());
        }
        r
    }
    fn status(&self, transitioned: bool) -> NativeStatus {
        NativeStatus {
            id: Some(if transitioned { NEXT_STATE } else { STATE }.into()),
            name: Some(
                if transitioned {
                    "Review Ready"
                } else {
                    "Needs Context"
                }
                .into(),
            ),
        }
    }
    fn arm(&self, step: Step) {
        let f = &self.0;
        match step {
  Step::Capabilities=>{},Step::Metadata=>{states(f,false);f.json(200,serde_json::json!({"data":{"team":{"id":TEAM,"labels":page(serde_json::json!([]),false,None)}}}));},Step::EmptyList=>f.json(200,serde_json::json!({"data":{"issues":page(serde_json::json!([]),false,None)}})),Step::List=>f.json(200,serde_json::json!({"data":{"issues":page(serde_json::json!([initial()]),false,None)}})),Step::Search=>f.json(200,serde_json::json!({"data":{"searchIssues":page(serde_json::json!([initial()]),false,None)}})),Step::Get=>f.json(200,serde_json::json!({"data":{"issue":initial()}})),Step::Create=>{states(f,false);mutation(f,"issueCreate",created(false,false));},Step::Update=>{f.json(200,serde_json::json!({"data":{"issue":created(false,false)}}));mutation(f,"issueUpdate",created(true,false));},Step::Transition=>{f.json(200,serde_json::json!({"data":{"issue":created(true,false)}}));states(f,true);mutation(f,"issueUpdate",created(true,true));}
 }
    }
    fn execute(&self, action: IssueAction) -> PortFuture<'_, IssueCallOutcome> {
        Box::pin(async move { Ok(self.0.call(action).await) })
    }
}
