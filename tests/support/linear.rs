use super::support::Fixture;
use agentic_delivery_manager::issues::{linear::LinearAdapter, *};
use std::sync::Arc;
pub const TEAM: &str = "11111111-1111-4111-8111-111111111111";
pub const STATE: &str = "22222222-2222-4222-8222-222222222222";
pub const USER: &str = "33333333-3333-4333-8333-333333333333";
pub const LABEL: &str = "44444444-4444-4444-8444-444444444444";
pub const ISSUE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub fn fixture(auth: LinearAuthentication) -> Fixture {
    Fixture::new(
        TrackerConnection::Linear {
            api_base: "https://linear.invalid/graphql".into(),
            team: TEAM.into(),
            authentication: auth,
            credential_env: "USER_LINEAR_CREDENTIAL".into(),
        },
        |client| Arc::new(LinearAdapter::new(client)),
    )
}
pub fn reference(f: &Fixture, id: &str) -> IssueRef {
    IssueRef {
        connection: "primary".into(),
        provider: Provider::Linear,
        scope: f.config.scope().unwrap(),
        native: NativeIssueId::Linear {
            id: id.into(),
            identifier: None,
        },
    }
}
pub fn page(nodes: serde_json::Value, more: bool, cursor: Option<&str>) -> serde_json::Value {
    serde_json::json!({"nodes":nodes,"pageInfo":{"hasNextPage":more,"endCursor":cursor}})
}
pub fn issue(id: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"identifier":"ADM-12","title":"Native issue","description":"# Native Markdown\n\nBody.","team":{"id":TEAM},"state":{"id":STATE,"name":"Needs Context","team":{"id":TEAM}},"assignee":{"id":USER,"name":"Native User"},"labels":page(serde_json::json!([{"id":LABEL,"name":"Native Label","team":null}]),false,None),"parent":null,"priority":2.0,"url":"https://linear.app/example/issue/ADM-12"})
}
