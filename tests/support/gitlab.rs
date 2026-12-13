use super::support::Fixture;
use agentic_delivery_manager::issues::{gitlab::GitlabAdapter, http::fake::*, *};
use std::sync::Arc;
pub fn fixture(project: &str, base: &str) -> Fixture {
    Fixture::new(
        TrackerConnection::Gitlab {
            api_base: base.into(),
            project: project.into(),
            credential_env: "USER_GITLAB_TOKEN".into(),
        },
        |client| Arc::new(GitlabAdapter::new(client)),
    )
}
pub fn project(f: &Fixture) {
    f.json(
        200,
        serde_json::json!({"id":42,"path_with_namespace":"group/sub/repo"}),
    );
}
pub fn terminal(f: &Fixture, value: serde_json::Value) {
    f.fake.push(Script::Response {
        status: 200,
        headers: vec![("x-next-page".into(), "".into())],
        body: vec![BodyEvent::Chunk(value.to_string().into_bytes())],
    });
}
pub fn issue(iid: u64) -> serde_json::Value {
    serde_json::json!({"id":9000+iid,"iid":iid,"project_id":42,"title":"Native issue","description":"# Native Markdown\n\nBody.","state":"opened","labels":["native-label"],"assignees":[{"id":456,"username":"native-user"}],"issue_type":"issue","web_url":format!("https://web.invalid/group/sub/repo/-/issues/{iid}"),"confidential":false})
}
