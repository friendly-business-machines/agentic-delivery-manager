use super::support::Fixture;
use agentic_delivery_manager::issues::{gitea::GiteaAdapter, http::fake::*, *};
use std::sync::Arc;
pub const BASE: &str = "https://gitea.invalid/root/api/v1";
pub fn fixture() -> Fixture {
    Fixture::new(
        TrackerConnection::Gitea {
            api_base: BASE.into(),
            repository: "Owner/Repo".into(),
            credential_env: "USER_GITEA_TOKEN".into(),
        },
        |client| Arc::new(GiteaAdapter::new(client)),
    )
}
pub fn version(f: &Fixture) {
    f.json(200, serde_json::json!({"version":"1.24.0"}));
}
pub fn terminal(f: &Fixture, value: serde_json::Value) {
    let count = value.as_array().unwrap().len();
    f.fake.push(Script::Response {
        status: 200,
        headers: vec![("x-total-count".into(), count.to_string())],
        body: vec![BodyEvent::Chunk(value.to_string().into_bytes())],
    });
}
pub fn issue(number: u64) -> serde_json::Value {
    serde_json::json!({"id":9000+number,"number":number,"url":format!("{BASE}/repos/owner/repo/issues/{number}"),"title":"Native issue","body":"# Native Markdown\n\nBody.","state":"open","labels":[{"id":123,"name":"Native Label"}],"assignees":[{"id":456,"login":"native-user"}],"pull_request":null,"repository":{"id":42,"owner":"owner","name":"repo","full_name":"owner/repo"},"html_url":format!("https://gitea.invalid/root/owner/repo/issues/{number}"),"is_locked":false})
}
