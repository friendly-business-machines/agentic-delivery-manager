use super::*;
use agentic_delivery_manager::issues::{integrations::*, process::NativeCallId};

fn read() -> DiscoveryRead {
    DiscoveryRead {
        epoch: "startup-1".into(),
        read: "poll-1".into(),
        connection: "primary".into(),
        query: IssueQuery::default(),
    }
}
async fn check(
    executor: &TrackerIntegrations,
    connection: &TrackerConnection,
    secret: Option<&Secret>,
) {
    let result = executor
        .read(&read(), connection, secret)
        .await
        .unwrap()
        .into_result();
    result.validate().unwrap();
    assert_eq!(result.operation, Operation::List);
    assert_eq!(result.outcome, Outcome::Succeeded, "{result:?}");
    let ResultData::Issues(page) = result.data else {
        panic!()
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].reference.provider, connection.provider());
}
#[tokio::test]
async fn all_six_read_only_discovery_paths_use_real_provider_construction_without_fake_visits() {
    let f = Backlog(backlog::Fixture::new(backlog::SAFE_CONFIG));
    f.arm(Step::List);
    check(&f.0.executor, &f.0.connection, None).await;
    for call in f.0.scope.calls() {
        assert!(
            matches!(call.id, NativeCallId::Discovery { ref epoch, ref read, .. } if epoch == "startup-1" && read == "poll-1")
        );
        assert!(
            call.args == ["--version"] || call.args.starts_with(&["task".into(), "list".into()])
        );
    }
    let f = beads_conformance::Beads(beads::Fixture::new());
    f.arm(Step::List);
    check(&f.0.executor, &f.0.connection, None).await;
    for call in f.0.scope.calls() {
        assert!(matches!(call.id, NativeCallId::Discovery { .. }));
        assert!(matches!(
            call.args[0].as_str(),
            "version" | "config" | "list"
        ));
    }
    let secret = Secret::new(support::TOKEN.into()).unwrap();
    let github = github_conformance::Github(github_fixture::fixture());
    github.arm(Step::List);
    check(&github.0.integrations, &github.0.config, Some(&secret)).await;
    assert!(
        github
            .0
            .fake
            .calls()
            .iter()
            .all(|call| call.method == agentic_delivery_manager::issues::http::HttpMethod::Get)
    );
    let linear = linear_conformance::Linear(linear_fixture::fixture(LinearAuthentication::ApiKey));
    linear.arm(Step::List);
    check(&linear.0.integrations, &linear.0.config, Some(&secret)).await;
    for call in linear.0.fake.calls() {
        let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
        assert!(!body["query"].as_str().unwrap().contains("mutation"));
    }
    let gitlab = gitlab_conformance::fixture("42", "https://gitlab.invalid/api/v4");
    gitlab.arm(Step::List);
    check(&gitlab.0.integrations, &gitlab.0.config, Some(&secret)).await;
    assert!(
        gitlab
            .0
            .fake
            .calls()
            .iter()
            .all(|call| call.method == agentic_delivery_manager::issues::http::HttpMethod::Get)
    );
    let gitea = gitea_conformance::fixture();
    gitea.arm(Step::List);
    check(&gitea.0.integrations, &gitea.0.config, Some(&secret)).await;
    assert!(
        gitea
            .0
            .fake
            .calls()
            .iter()
            .all(|call| call.method == agentic_delivery_manager::issues::http::HttpMethod::Get)
    );
}
#[tokio::test]
async fn unknown_native_discovery_scope_requires_proof_before_settlement() {
    use agentic_delivery_manager::triggers::discovery::{
        DetectionPort, IntegratedReader, ScanError,
    };
    let fixture = backlog::Fixture::with_stop_on_cancel(backlog::SAFE_CONFIG, false);
    let mut script = agentic_delivery_manager::issues::process::fake::Script::output("1.57.4");
    script.descendants_alive = true;
    fixture.scope.push(script);
    let scope = fixture.scope.clone();
    let connection = fixture.connection.clone();
    let _root = fixture.root;
    let reader = IntegratedReader::new(
        std::sync::Arc::new(fixture.executor),
        std::sync::Arc::new(NoCredentials),
        1,
    )
    .unwrap();
    assert_eq!(
        reader.read(&read(), &connection).await,
        Err(ScanError::Uncertain)
    );
    assert_eq!(reader.settle().await, Err(ScanError::Uncertain));
    let calls = scope.calls();
    assert_eq!(calls.len(), 1);
    assert!(matches!(calls[0].id, NativeCallId::Discovery { .. }));
    scope.stopped(&calls[0].id);
    reader.settle().await.unwrap();
}
#[tokio::test]
async fn discovery_rejects_missing_credentials_scope_changes_and_redacts_provider_echoes() {
    let f = github_fixture::fixture();
    assert!(f.integrations.read(&read(), &f.config, None).await.is_err());
    assert!(f.fake.calls().is_empty());
    let mut wrong = f.config.clone();
    if let TrackerConnection::Github { repository, .. } = &mut wrong {
        *repository = "another/project".into();
    }
    let secret = Secret::new(support::TOKEN.into()).unwrap();
    assert!(
        f.integrations
            .read(&read(), &wrong, Some(&secret))
            .await
            .is_err()
    );
    assert!(f.fake.calls().is_empty());
    f.json(403, serde_json::json!({"message":support::TOKEN}));
    let result = f
        .integrations
        .read(&read(), &f.config, Some(&secret))
        .await
        .unwrap()
        .into_result();
    assert!(
        !serde_json::to_string(&result)
            .unwrap()
            .contains(support::TOKEN)
    );
    assert_eq!(result.outcome, Outcome::Failed);
}
