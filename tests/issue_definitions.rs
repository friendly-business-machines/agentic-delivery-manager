use agentic_delivery_manager::{
    evaluation::evaluate,
    issues::*,
    load_factory,
    model::{Context, Limits, Node},
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs, path::Path};

fn literal(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(literal).collect::<Vec<_>>().join(",")
        ),
        Value::Object(values) => format!(
            "{{{}}}",
            values
                .iter()
                .map(|(k, v)| format!("{}:{}", json!(k), literal(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => value.to_string(),
    }
}
fn reference(number: u64) -> IssueRef {
    IssueRef {
        connection: "primary".into(),
        provider: Provider::Github,
        scope: IssueScope::Repository {
            owner: "example".into(),
            repository: "project".into(),
        },
        native: NativeIssueId::Number {
            number,
            api_id: None,
        },
    }
}
fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn project(version: u32, code: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let settings = if version == 2 {
        "[issue_trackers.primary]\nprovider='github'\napi_base='https://api.github.com'\nrepository='example/project'\ncredential_env='ADM_UNUSED_TOKEN'\n"
    } else {
        ""
    };
    put(
        root.path(),
        ".adm/project.toml",
        &format!("schema_version={version}\nname='issue-definitions'\n{settings}"),
    );
    put(root.path(), ".adm/workflows/main.py", code);
    root
}
fn workflow(operation: Operation, kwargs: &str) -> String {
    let routes = operation
        .outcomes()
        .iter()
        .map(|o| format!("route('work','{}','done')", o.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "from adm import workflow, issue, terminal, route\nworkflow('fixture','work',[issue('work',tracker='primary',operation='{}'{kwargs}),terminal('done','Done','succeeded')],[{routes}])\n",
        json!(operation).as_str().unwrap()
    )
}
fn inputs() -> Vec<(Operation, Value, Option<IssueRef>)> {
    vec![
        (Operation::Capabilities, json!({}), None),
        (
            Operation::Metadata,
            json!({"categories":["statuses"]}),
            None,
        ),
        (
            Operation::List,
            json!({"text":"native search","page":{"size":10}}),
            None,
        ),
        (Operation::Get, json!({}), Some(reference(12))),
        (
            Operation::Create,
            json!({"title":"Created","description":"Literal text"}),
            None,
        ),
        (
            Operation::Update,
            json!({"title":"Updated"}),
            Some(reference(12)),
        ),
        (
            Operation::Transition,
            json!({"status":{"id":null,"name":"open"}}),
            Some(reference(12)),
        ),
        (Operation::CommentsList, json!({}), Some(reference(12))),
        (
            Operation::CommentAdd,
            json!({"body":"Review approved."}),
            Some(reference(12)),
        ),
        (Operation::RelationsList, json!({}), Some(reference(12))),
        (
            Operation::RelationAdd,
            json!({"kind":"blocked_by","other":reference(13)}),
            Some(reference(12)),
        ),
        (
            Operation::RelationRemove,
            json!({"relation_id":"native-link-id"}),
            Some(reference(12)),
        ),
    ]
}
#[test]
fn every_issue_builder_constructs_owned_inert_nodes_not_commands_or_callbacks() {
    for (operation, args, target) in inputs() {
        let kwargs = format!(
            ",arguments={},target={}",
            literal(&args),
            literal(&json!(target))
        );
        let code = workflow(operation, &kwargs);
        let graph = evaluate("issue.py", &code, &BTreeMap::new(), &Limits::default()).unwrap();
        assert_eq!(graph.nodes.len(), 2);
        assert!(
            matches!(&graph.nodes[0], Node::Issue { operation:actual,.. } if *actual==operation)
        );
        assert!(
            !graph
                .nodes
                .iter()
                .any(|n| matches!(n, Node::Command { .. } | Node::Agent { .. }))
        );
        let root = project(2, &code);
        let factory = load_factory(root.path()).unwrap();
        let graph = &factory.workflows["fixture"].graph;
        assert!(graph.nodes[0].executable());
        assert_eq!(graph.nodes[0].context(), Context::Proposal);
        assert_eq!(
            graph.nodes[0].outcomes(),
            operation
                .outcomes()
                .into_iter()
                .map(Outcome::as_str)
                .collect::<Vec<_>>()
        );
        let args = IssueArguments::decode(operation, args.as_object().unwrap().clone()).unwrap();
        args.validate("primary").unwrap();
        let action = args.bind(target).unwrap();
        IssueRequest {
            schema_version: 1,
            connection: "primary".into(),
            action,
        }
        .validate()
        .unwrap();
        let bytes = factory.canonical_bytes().unwrap();
        let restored: agentic_delivery_manager::model::ResolvedFactory =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored, factory);
    }
}
#[test]
fn factory_owns_its_terminal_without_injected_merge_issue_closure_or_recovery_entrypoint() {
    let code = "from adm import workflow, terminal\nworkflow('fixture','own-end',[terminal('own-end','Factory chosen endpoint','succeeded')],[])";
    let root = project(2, code);
    let factory = load_factory(root.path()).unwrap();
    assert_eq!(factory.workflows.len(), 1);
    let graph = &factory.workflows["fixture"].graph;
    assert_eq!(graph.entry, "own-end");
    assert_eq!(graph.nodes.len(), 1);
    assert!(matches!(&graph.nodes[0], Node::Terminal { .. }));
    assert!(graph.routes.is_empty());
    assert!(graph.on_runtime_limit.is_none());
    assert!(graph.max_runtime_seconds.is_none());
    assert!(!serde_json::to_string(graph).unwrap().contains("recovery"));
}
#[test]
fn version_one_issue_nodes_and_cross_version_frozen_payloads_are_rejected() {
    let code = workflow(Operation::Capabilities, "");
    let root = project(1, &code);
    assert!(
        load_factory(root.path())
            .unwrap_err()
            .to_string()
            .contains("require schema_version = 2")
    );
    let root = project(2, &code);
    let mut factory = load_factory(root.path()).unwrap();
    factory.schema_version = 1;
    factory.issue_trackers.clear();
    assert!(factory.canonical_bytes().is_err());
    let root = project(2, &code);
    let factory = load_factory(root.path()).unwrap();
    let mut wire = serde_json::to_value(factory).unwrap();
    wire["schema_version"] = json!(1);
    wire.as_object_mut().unwrap().remove("issue_trackers");
    assert!(
        serde_json::from_value::<agentic_delivery_manager::model::ResolvedFactory>(wire).is_err()
    );
}
#[test]
fn runtime_input_files_and_context_selectors_are_declared_not_opened_or_selected() {
    let code = workflow(
        Operation::CommentAdd,
        ",request_file='requests/not-created.json',target={'context':'task'},context='task',result_file='handoffs/{run}/{token}/{visit}.json'",
    );
    let root = project(2, &code);
    let factory = load_factory(root.path()).unwrap();
    assert!(!root.path().join("requests").exists());
    assert!(!root.path().join("handoffs").exists());
    assert!(
        matches!(&factory.workflows["fixture"].graph.nodes[0],Node::Issue{target:Some(IssueTarget::Context(ContextTarget{context:Context::Task})),request_file:Some(path),..} if path=="requests/not-created.json")
    );
    let code = workflow(
        Operation::CommentAdd,
        ",request_file='requests/not-created.json'",
    );
    load_factory(project(2, &code).path()).unwrap(); // Concrete target can be supplied in runtime request data.
}
#[test]
fn operation_specific_shapes_reject_unknown_fields_wrong_types_and_output_expressions() {
    for (operation, kwargs) in [
        (Operation::Create, ",arguments={}"),
        (Operation::Capabilities, ",arguments={'argv':['sh'] }"),
        (
            Operation::CommentAdd,
            ",target={'context':'proposal'},arguments={'body':{'from_node':'review','path':'summary'}}",
        ),
        (
            Operation::Transition,
            ",target={'context':'proposal'},arguments={'status':'done'}",
        ),
        (
            Operation::Update,
            ",target={'context':'proposal'},arguments={'title':'new','automatic_retry':True}",
        ),
        (Operation::Get, ",target={'context':'task'}"),
        (
            Operation::Create,
            ",target={'context':'proposal'},arguments={'title':'new'}",
        ),
        (
            Operation::CommentAdd,
            ",target={'context':'proposal'},arguments={'body':'ok'},request_file='request.json'",
        ),
    ] {
        let code = workflow(operation, kwargs);
        let root = project(2, &code);
        assert!(load_factory(root.path()).is_err(), "accepted {kwargs}");
    }
    let mut bad = Map::new();
    bad.insert("body".into(), json!({"node":"review"}));
    assert!(IssueArguments::decode(Operation::CommentAdd, bad).is_err());
    let mut node = json!({"kind":"issue","id":"node","tracker":"primary","operation":"get","target":{"context":"proposal"},"argv":["adm","issue"]});
    assert!(serde_json::from_value::<Node>(node.clone()).is_err());
    node.as_object_mut().unwrap().remove("argv");
    node["target"]["output"] = json!("other-node");
    assert!(serde_json::from_value::<Node>(node).is_err());
}

#[test]
fn every_fixed_outcome_needs_one_route_and_unknown_completions_have_no_fallback() {
    use agentic_delivery_manager::decisions::{Decision, resolve_outcome};
    let full = workflow(Operation::List, "");
    for outcome in Operation::List.outcomes() {
        let code = full
            .replace(&format!("route('work','{}','done'),", outcome.as_str()), "")
            .replace(&format!(",route('work','{}','done')", outcome.as_str()), "");
        let message = load_factory(project(2, &code).path())
            .unwrap_err()
            .to_string();
        assert!(message.contains(outcome.as_str()), "{message}");
    }
    let extra = full.replace("'done')])", "'done'),route('work','invented','done')])");
    assert!(load_factory(project(2, &extra).path()).is_err());
    let code = workflow(Operation::Get, ",target={'context':'proposal'}");
    let code = code
        .replace(
            "terminal('done'",
            "human('manual','Unsupported operation?',{'skip':'Skip'}),terminal('done'",
        )
        .replace(
            "from adm import workflow, issue, terminal, route",
            "from adm import workflow, issue, human, terminal, route",
        )
        .replace(
            "route('work','unsupported','done')",
            "route('work','unsupported','manual')",
        )
        .replace("'done')])", "'done'),route('manual','skip','done')])");
    let factory = load_factory(project(2, &code).path()).unwrap();
    let graph = &factory.workflows["fixture"].graph;
    assert_eq!(
        resolve_outcome(graph, "work", Some("unsupported")).unwrap(),
        Decision::Next("manual".into())
    );
    assert!(resolve_outcome(graph, "work", Some("uncertain")).is_err());
    assert!(resolve_outcome(graph, "work", Some("complete")).is_err());
    assert!(resolve_outcome(graph, "work", None).is_err());
}

#[test]
fn tracker_operation_and_native_reference_mismatches_have_source_aware_errors() {
    let base = workflow(Operation::Get, ",target={'context':'proposal'}");
    let unknown = base.replace("tracker='primary'", "tracker='missing'");
    let message = load_factory(project(2, &unknown).path())
        .unwrap_err()
        .to_string();
    assert!(
        message.contains(".adm/workflows/main.py")
            && message.contains("work")
            && message.contains("missing")
    );
    let unknown = base.replace("operation='get'", "operation='raw_http'");
    assert!(load_factory(project(2, &unknown).path()).is_err());
    let mut target = reference(12);
    target.scope = IssueScope::Repository {
        owner: "other".into(),
        repository: "scope".into(),
    };
    let code = workflow(
        Operation::Get,
        &format!(",target={}", literal(&json!(target))),
    );
    assert!(
        load_factory(project(2, &code).path())
            .unwrap_err()
            .to_string()
            .contains("provider/scope")
    );
    let target = IssueRef {
        connection: "primary".into(),
        provider: Provider::Beads,
        scope: IssueScope::LocalProject { root: ".".into() },
        native: NativeIssueId::Local { id: "bd-12".into() },
    };
    let code = workflow(
        Operation::Get,
        &format!(",target={}", literal(&json!(target))),
    );
    assert!(
        load_factory(project(2, &code).path())
            .unwrap_err()
            .to_string()
            .contains("provider/scope")
    );
}

#[test]
fn request_and_result_paths_only_allow_closed_substitutions_and_visit_unique_outputs() {
    for path in [
        "../outside.json",
        "/outside.json",
        "handoffs/{node.output}.json",
        "C:/outside.json",
        "handoffs//file.json",
    ] {
        let code = workflow(
            Operation::CommentAdd,
            &format!(",request_file={}", json!(path)),
        );
        assert!(
            load_factory(project(2, &code).path()).is_err(),
            "accepted {path}"
        );
    }
    for path in [
        "latest.json",
        "../{visit}.json",
        "/outside/{visit}.json",
        "handoffs/{visit}/{output}.json",
        "handoffs/{visit}/",
    ] {
        let code = workflow(
            Operation::Capabilities,
            &format!(",result_file={}", json!(path)),
        );
        assert!(
            load_factory(project(2, &code).path()).is_err(),
            "accepted {path}"
        );
    }
    for path in [
        "handoffs/{visit}.json",
        "handoffs/{run}/{token}/{visit}.json",
    ] {
        let code = workflow(
            Operation::Capabilities,
            &format!(",result_file={}", json!(path)),
        );
        load_factory(project(2, &code).path()).unwrap();
    }
}

#[test]
fn known_optional_features_can_remain_in_an_offline_graph_without_live_capability_probes() {
    let code = workflow(Operation::RelationAdd, ",request_file='not-created.json'");
    let root = project(2, &code);
    put(
        root.path(),
        ".adm/project.toml",
        "schema_version=2\nname='optional-feature'\n[issue_trackers.primary]\nprovider='backlog_md'\nroot='not-created'\nexecutable='/not-installed/backlog'\n",
    );
    let factory = load_factory(root.path()).unwrap();
    assert!(matches!(
        factory.workflows["fixture"].graph.nodes[0],
        Node::Issue {
            operation: Operation::RelationAdd,
            ..
        }
    ));
    assert!(!root.path().join("not-created").exists());
    // This native feature is deliberately retained for a runtime unsupported route.
    assert_eq!(
        factory.workflows["fixture"]
            .graph
            .routes
            .iter()
            .filter(|r| r.outcome == "unsupported")
            .count(),
        1
    );
}
