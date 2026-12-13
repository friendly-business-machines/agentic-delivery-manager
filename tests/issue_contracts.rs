use agentic_delivery_manager::issues::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn roundtrip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let bytes = serde_json::to_vec(value).unwrap();
    assert_eq!(*value, serde_json::from_slice::<T>(&bytes).unwrap());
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
            api_id: Some(format!("api-{number}")),
        },
    }
}
fn status() -> NativeStatus {
    NativeStatus {
        id: None,
        name: Some("awaiting-design".into()),
    }
}
fn issue() -> IssueRecord {
    IssueRecord {
        reference: reference(12),
        title: "A native issue".into(),
        description: None,
        status: status(),
        labels: vec![],
        assignees: vec![],
        provider_data: BTreeMap::new(),
    }
}
fn comment() -> Comment {
    Comment {
        issue: reference(12),
        id: Some("comment-1".into()),
        body: "**Review**\nApproved".into(),
        author: None,
        created_at: None,
        system: false,
    }
}
fn relationship() -> Relationship {
    Relationship {
        id: "relation-1".into(),
        issue: reference(12),
        kind: RelationshipKind::BlockedBy,
        other: reference(13),
    }
}
fn capabilities() -> Capabilities {
    Capabilities {
        operations: Operation::ALL
            .into_iter()
            .map(|op| {
                (
                    op,
                    Support {
                        implemented: true,
                        availability: Availability::Unknown {
                            reason: "not probed".into(),
                        },
                        evidence: "contract fixture, not a live permission check".into(),
                    },
                )
            })
            .collect(),
        fields: BTreeMap::new(),
        filters: BTreeMap::new(),
        relationships: BTreeMap::new(),
    }
}
fn page<T>(items: Vec<T>) -> Page<T> {
    Page {
        items,
        continuation: None,
        completeness: Completeness::Complete,
    }
}
fn request(action: IssueAction) -> IssueRequest {
    IssueRequest {
        schema_version: ISSUE_CONTRACT_VERSION,
        connection: "primary".into(),
        action,
    }
}
fn actions() -> Vec<IssueAction> {
    vec![
        IssueAction::Capabilities,
        IssueAction::Metadata {
            categories: vec![MetadataKind::Statuses],
            page: PageRequest::default(),
        },
        IssueAction::List {
            query: IssueQuery::default(),
        },
        IssueAction::Get {
            issue: reference(12),
        },
        IssueAction::Create {
            fields: CreateFields {
                title: "Create".into(),
                description: Some("Body".into()),
                status: Some(status()),
                labels: vec!["label-id".into()],
                assignees: vec!["user-id".into()],
                provider_fields: BTreeMap::new(),
            },
        },
        IssueAction::Update {
            issue: reference(12),
            patch: IssuePatch {
                title: Some("Changed".into()),
                ..Default::default()
            },
        },
        IssueAction::Transition {
            issue: reference(12),
            status: status(),
        },
        IssueAction::CommentsList {
            issue: reference(12),
            page: PageRequest::default(),
        },
        IssueAction::CommentAdd {
            issue: reference(12),
            body: "Review approved".into(),
        },
        IssueAction::RelationsList {
            issue: reference(12),
            page: PageRequest::default(),
        },
        IssueAction::RelationAdd {
            issue: reference(12),
            kind: RelationshipKind::BlockedBy,
            other: reference(13),
        },
        IssueAction::RelationRemove {
            issue: reference(12),
            relation_id: "relation-1".into(),
        },
    ]
}
fn success_data(op: Operation) -> ResultData {
    match op {
        Operation::Capabilities => ResultData::Capabilities(capabilities()),
        Operation::Metadata => ResultData::Metadata(Metadata {
            categories: BTreeMap::from([(
                MetadataKind::Statuses,
                page(vec![MetadataEntry {
                    id: "state-id".into(),
                    name: "Awaiting design".into(),
                }]),
            )]),
            unavailable: BTreeMap::new(),
        }),
        Operation::List => ResultData::Issues(page(vec![issue()])),
        Operation::Get | Operation::Create | Operation::Update | Operation::Transition => {
            ResultData::Issue(Box::new(issue()))
        }
        Operation::CommentsList => ResultData::Comments(page(vec![comment()])),
        Operation::CommentAdd => ResultData::Comment(comment()),
        Operation::RelationsList => ResultData::Relationships(page(vec![relationship()])),
        Operation::RelationAdd => ResultData::Relationship(relationship()),
        Operation::RelationRemove => ResultData::Acknowledgement {
            reference: Some(reference(12)),
        },
    }
}
#[test]
fn every_operation_has_typed_roundtrippable_requests_and_success_results() {
    let actions = actions();
    assert_eq!(actions.len(), Operation::ALL.len());
    for (action, op) in actions.into_iter().zip(Operation::ALL) {
        assert_eq!(action.operation(), op);
        let req = request(action);
        req.validate().unwrap();
        roundtrip(&req);
        let result = IssueResult {
            schema_version: 1,
            operation: op,
            outcome: Outcome::Succeeded,
            data: success_data(op),
            error: None,
        };
        result.validate().unwrap();
        roundtrip(&result);
        assert_eq!(
            serde_json::to_value(op).unwrap(),
            json!(serde_json::to_value(&req.action).unwrap()["operation"])
        );
    }
}
#[test]
fn failures_are_structured_and_uncertain_effects_cannot_route() {
    let cases = [
        (ErrorKind::NotFoundOrInaccessible, Outcome::NotFound),
        (ErrorKind::Unsupported, Outcome::Unsupported),
        (ErrorKind::Conflict, Outcome::Conflict),
        (ErrorKind::Authentication, Outcome::Failed),
        (ErrorKind::Permission, Outcome::Failed),
        (ErrorKind::InvalidInput, Outcome::Failed),
        (ErrorKind::Throttled, Outcome::Failed),
        (ErrorKind::Transport, Outcome::Failed),
        (ErrorKind::Protocol, Outcome::Failed),
        (ErrorKind::Limit, Outcome::Failed),
        (ErrorKind::UnsupportedVersion, Outcome::Failed),
    ];
    for op in Operation::ALL {
        for (kind, outcome) in cases {
            let result = IssueResult {
                schema_version: 1,
                operation: op,
                outcome,
                data: ResultData::None,
                error: Some(IssueError {
                    kind,
                    code: Some("safe-code".into()),
                    message: "Definitive rejection".into(),
                }),
            };
            result.validate().unwrap();
            roundtrip(&result);
            let evidence = IssueEvidence::Confirmed {
                result: Box::new(result.clone()),
            };
            roundtrip(&evidence);
            assert_eq!(evidence.outcome(), Some(outcome));
            let mut bad = result.clone();
            bad.outcome = Outcome::Succeeded;
            assert!(bad.validate().is_err());
            let mut bad = result;
            bad.data = success_data(op);
            assert!(bad.validate().is_err());
        }
    }
    let uncertain = IssueEvidence::Uncertain {
        reason: "Response lost after send".into(),
    };
    roundtrip(&uncertain);
    assert_eq!(uncertain.outcome(), None);
    assert!(serde_json::from_value::<Outcome>(json!("uncertain")).is_err());
    assert!(serde_json::from_value::<Outcome>(json!("complete")).is_err());
}
#[test]
fn empty_pages_are_explicit_not_a_business_completion() {
    for (op, data) in [
        (Operation::List, ResultData::Issues(page(vec![]))),
        (Operation::CommentsList, ResultData::Comments(page(vec![]))),
        (
            Operation::RelationsList,
            ResultData::Relationships(page(vec![])),
        ),
    ] {
        let mut result = IssueResult {
            schema_version: 1,
            operation: op,
            outcome: Outcome::Empty,
            data,
            error: None,
        };
        result.validate().unwrap();
        roundtrip(&result);
        result.outcome = Outcome::Succeeded;
        assert!(result.validate().is_err());
        result.operation = Operation::Create;
        result.outcome = Outcome::Empty;
        assert!(result.validate().is_err());
    }
    for op in Operation::ALL {
        assert_eq!(op.outcomes().contains(&Outcome::Empty), op.is_collection());
        assert_eq!(
            op.is_mutation(),
            matches!(
                op,
                Operation::Create
                    | Operation::Update
                    | Operation::Transition
                    | Operation::CommentAdd
                    | Operation::RelationAdd
                    | Operation::RelationRemove
            )
        );
        for outcome in op.outcomes() {
            assert_eq!(json!(outcome), json!(outcome.as_str()));
        }
    }
}
#[test]
fn patch_omission_clear_and_set_are_distinct_and_unknown_core_fields_rejected() {
    let title: IssuePatch = serde_json::from_value(json!({"title":"New title"})).unwrap();
    assert_eq!(title.description, FieldPatch::Omitted);
    assert_eq!(
        serde_json::to_value(&title).unwrap(),
        json!({"title":"New title"})
    );
    let cleared: IssuePatch =
        serde_json::from_value(json!({"description":{"change":"clear"}})).unwrap();
    let set: IssuePatch =
        serde_json::from_value(json!({"description":{"change":"set","value":""}})).unwrap();
    assert_ne!(cleared, set);
    for patch in [title, cleared, set] {
        patch.validate().unwrap();
        roundtrip(&patch);
    }
    assert!(serde_json::from_value::<IssuePatch>(json!({"state":"closed"})).is_err());
    assert!(serde_json::from_value::<IssuePatch>(json!({"description":null})).is_err());
    assert!(serde_json::from_str::<IssuePatch>(r#"{"title":"A","title":"B"}"#).is_err());
    assert!(IssuePatch::default().validate().is_err());
    assert!(
        IssuePatch {
            title: Some(" ".into()),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    let native = IssuePatch {
        provider_fields: BTreeMap::from([(
            "native_feature".into(),
            FieldPatch::Set(json!("native-value")),
        )]),
        ..Default::default()
    };
    native.validate().unwrap();
    roundtrip(&native);
    // Contract preserves the request; only an explicit capability can authorize the native field.
    assert!(
        capabilities()
            .field(Operation::Update, "native_feature")
            .is_none()
    );
}
#[test]
fn collection_changes_require_explicit_nonconflicting_semantics() {
    for patch in [
        CollectionPatch::Set { values: vec![] },
        CollectionPatch::Set {
            values: vec!["one".into()],
        },
        CollectionPatch::Delta {
            add: vec!["one".into()],
            remove: vec!["two".into()],
        },
    ] {
        patch.validate().unwrap();
        roundtrip(&patch);
    }
    for patch in [
        CollectionPatch::Set {
            values: vec!["one".into(), "one".into()],
        },
        CollectionPatch::Set {
            values: vec!["".into()],
        },
        CollectionPatch::Delta {
            add: vec![],
            remove: vec![],
        },
        CollectionPatch::Delta {
            add: vec!["one".into()],
            remove: vec!["one".into()],
        },
    ] {
        assert!(patch.validate().is_err());
    }
    assert!(
        serde_json::from_value::<CollectionPatch>(json!({"mode":"set","values":[],"add":["one"]}))
            .is_err()
    );
}
#[test]
fn qualified_references_distinguish_scopes_native_ids_and_display_names() {
    let one = reference(12);
    let mut two = one.clone();
    two.scope = IssueScope::Repository {
        owner: "example".into(),
        repository: "another".into(),
    };
    assert_ne!(one, two);
    assert!(one.validate_connection("another").is_err());
    for reference in [
        one,
        two,
        IssueRef {
            connection: "linear".into(),
            provider: Provider::Linear,
            scope: IssueScope::LinearTeam {
                team: "team-uuid".into(),
            },
            native: NativeIssueId::Linear {
                id: "api-uuid".into(),
                identifier: Some("ENG-12".into()),
            },
        },
        IssueRef {
            connection: "local".into(),
            provider: Provider::BacklogMd,
            scope: IssueScope::LocalProject { root: ".".into() },
            native: NativeIssueId::Local {
                id: "BACK-12".into(),
            },
        },
    ] {
        reference.validate().unwrap();
        roundtrip(&reference);
    }
    for provider in [Provider::Beads, Provider::Gitlab, Provider::Gitea] {
        let reference = match provider {
            Provider::Beads => IssueRef {
                connection: "beads".into(),
                provider,
                scope: IssueScope::LocalProject { root: ".".into() },
                native: NativeIssueId::Local { id: "bd-12".into() },
            },
            Provider::Gitlab => IssueRef {
                connection: "gitlab".into(),
                provider,
                scope: IssueScope::GitlabProject {
                    project: "group/project".into(),
                },
                native: NativeIssueId::Number {
                    number: 12,
                    api_id: Some("987".into()),
                },
            },
            _ => {
                let mut reference = reference(12);
                reference.provider = provider;
                reference
            }
        };
        reference.validate().unwrap();
        roundtrip(&reference);
    }
    let mut bad = reference(0);
    assert!(bad.validate().is_err());
    bad.native = NativeIssueId::Local { id: "12".into() };
    assert!(bad.validate().is_err());
    bad.native = NativeIssueId::Number {
        number: 12,
        api_id: None,
    };
    bad.scope = IssueScope::LinearTeam {
        team: "team".into(),
    };
    assert!(bad.validate().is_err());
}
#[test]
fn relationship_direction_and_parentage_are_not_conflated() {
    for kind in [
        RelationshipKind::BlockedBy,
        RelationshipKind::ChildOf,
        RelationshipKind::Related,
    ] {
        let req = request(IssueAction::RelationAdd {
            issue: reference(12),
            kind,
            other: reference(13),
        });
        req.validate().unwrap();
        roundtrip(&req);
        let value = serde_json::to_value(&req).unwrap();
        assert_eq!(value["action"]["issue"]["native"]["number"], 12);
        assert_eq!(value["action"]["other"]["native"]["number"], 13);
    }
    let mut other = reference(12);
    other.native = NativeIssueId::Number {
        number: 12,
        api_id: None,
    };
    assert!(
        request(IssueAction::RelationAdd {
            issue: reference(12),
            kind: RelationshipKind::BlockedBy,
            other
        })
        .validate()
        .is_err()
    );
    let mut other = reference(13);
    other.connection = "other".into();
    assert!(
        request(IssueAction::RelationAdd {
            issue: reference(12),
            kind: RelationshipKind::Related,
            other
        })
        .validate()
        .is_err()
    );
}
#[test]
fn capability_absence_unknown_and_unimplemented_are_different() {
    let mut caps = capabilities();
    caps.validate().unwrap();
    roundtrip(&caps);
    caps.operations
        .get_mut(&Operation::RelationAdd)
        .unwrap()
        .implemented = false;
    caps.operations
        .get_mut(&Operation::RelationAdd)
        .unwrap()
        .availability = Availability::Unavailable {
        reason: "native protocol only replaces all dependencies".into(),
    };
    caps.validate().unwrap();
    roundtrip(&caps);
    caps.operations
        .get_mut(&Operation::RelationAdd)
        .unwrap()
        .availability = Availability::Available;
    assert!(caps.validate().is_err());
    caps.operations.remove(&Operation::RelationAdd);
    assert!(caps.validate().is_err());
}
#[test]
fn pagination_is_bounded_and_completeness_cannot_lie_about_a_cursor() {
    let cursor = Continuation {
        opaque: "native-cursor".into(),
        query_fingerprint: "query-digest".into(),
    };
    let mut page = Page {
        items: vec![issue()],
        continuation: Some(cursor.clone()),
        completeness: Completeness::More,
    };
    page.validate().unwrap();
    roundtrip(&page);
    page.completeness = Completeness::Complete;
    assert!(page.validate().is_err());
    page.continuation = None;
    page.completeness = Completeness::More;
    assert!(page.validate().is_err());
    page.completeness = Completeness::Incomplete {
        reason: "bounded projection".into(),
    };
    page.validate().unwrap();
    roundtrip(&page);
    page.items = vec![issue(); 101];
    assert!(page.validate().is_err());
    for size in [0, 101] {
        assert!(
            PageRequest {
                size,
                continuation: None
            }
            .validate()
            .is_err()
        );
    }
    PageRequest {
        size: 1,
        continuation: Some(cursor),
    }
    .validate()
    .unwrap();
}
#[test]
fn native_states_survive_without_a_normalized_lifecycle() {
    for status in [
        status(),
        NativeStatus {
            id: Some("custom-state-uuid".into()),
            name: Some("Waiting on astronomy".into()),
        },
    ] {
        status.validate().unwrap();
        roundtrip(&status);
    }
    assert!(
        NativeStatus {
            id: None,
            name: None
        }
        .validate()
        .is_err()
    );
    assert!(
        NativeStatus {
            id: Some("".into()),
            name: None
        }
        .validate()
        .is_err()
    );
}
#[test]
fn wrong_versions_data_kinds_and_malformed_references_fail_contract_validation() {
    let mut req = request(IssueAction::Capabilities);
    req.schema_version = 2;
    assert!(req.validate().is_err());
    let mut result = IssueResult {
        schema_version: 2,
        operation: Operation::Get,
        outcome: Outcome::Succeeded,
        data: ResultData::Issue(Box::new(issue())),
        error: None,
    };
    assert!(result.validate().is_err());
    result.schema_version = 1;
    result.data = ResultData::Comment(comment());
    assert!(result.validate().is_err());
    let mut bad = issue();
    bad.reference.native = NativeIssueId::Number {
        number: 0,
        api_id: None,
    };
    result.data = ResultData::Issue(Box::new(bad));
    assert!(result.validate().is_err());
    for mut value in actions()
        .into_iter()
        .map(|a| serde_json::to_value(request(a)).unwrap())
    {
        value["extra"] = Value::Bool(true);
        assert!(serde_json::from_value::<IssueRequest>(value).is_err());
    }
}
