use super::support::Fixture;
use agentic_delivery_manager::issues::{TrackerConnection, github::GithubAdapter};
use std::sync::Arc;
pub fn fixture() -> Fixture {
    Fixture::new(
        TrackerConnection::Github {
            api_base: "https://github.invalid/api/v3".into(),
            repository: "Owner/Repo".into(),
            credential_env: "USER_GITHUB_TOKEN".into(),
        },
        |client| Arc::new(GithubAdapter::new(client)),
    )
}
pub fn issue(number: u64) -> serde_json::Value {
    serde_json::json!({"id":9000+number,"number":number,"url":format!("https://github.invalid/api/v3/repos/owner/repo/issues/{number}"),"repository_url":"https://github.invalid/api/v3/repos/owner/repo","title":"Native issue","body":"# Native Markdown\n\nBody.","state":"open","state_reason":null,"labels":[{"id":123,"name":"native-label"}],"assignees":[{"id":456,"login":"native-user"}],"locked":false,"html_url":format!("https://web.invalid/owner/repo/issues/{number}")})
}
