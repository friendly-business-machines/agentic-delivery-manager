//! Pure input schemas and closed selectors for inert issue declarations.
use super::*;
use crate::model::{Context, Node};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextTarget {
    pub context: Context,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(untagged)]
pub enum IssueTarget {
    Context(ContextTarget),
    Literal(IssueRef),
    Starting(StartingIssueTarget),
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartingIssueTarget {
    pub starting_issue: bool,
}
pub const STARTING_CONNECTION: &str = "@starting";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataArguments {
    pub categories: Vec<MetadataKind>,
    #[serde(default)]
    pub page: PageRequest,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArguments {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TransitionArguments {
    status: NativeStatus,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentArguments {
    body: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RelationArguments {
    kind: RelationshipKind,
    other: IssueRef,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveArguments {
    relation_id: String,
}

/// Operation-specific arguments after shape checking, before explicit context binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueArguments {
    Capabilities,
    Metadata(MetadataArguments),
    List(IssueQuery),
    Get,
    Create(CreateFields),
    Update(IssuePatch),
    Transition(NativeStatus),
    CommentsList(PageRequest),
    CommentAdd(String),
    RelationsList(PageRequest),
    RelationAdd {
        kind: RelationshipKind,
        other: IssueRef,
    },
    RelationRemove(String),
}
impl IssueArguments {
    pub fn decode(operation: Operation, arguments: Map<String, Value>) -> ContractResult<Self> {
        fn decode<T: serde::de::DeserializeOwned>(value: &Value) -> ContractResult<T> {
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())
        }
        let value = Value::Object(arguments);
        Ok(match operation {
            Operation::Capabilities => {
                decode::<EmptyArguments>(&value)?;
                Self::Capabilities
            }
            Operation::Metadata => Self::Metadata(decode(&value)?),
            Operation::List => Self::List(decode(&value)?),
            Operation::Get => {
                decode::<EmptyArguments>(&value)?;
                Self::Get
            }
            Operation::Create => Self::Create(decode(&value)?),
            Operation::Update => Self::Update(decode(&value)?),
            Operation::Transition => {
                Self::Transition(decode::<TransitionArguments>(&value)?.status)
            }
            Operation::CommentsList => Self::CommentsList(decode(&value)?),
            Operation::CommentAdd => Self::CommentAdd(decode::<CommentArguments>(&value)?.body),
            Operation::RelationsList => Self::RelationsList(decode(&value)?),
            Operation::RelationAdd => {
                let args: RelationArguments = decode(&value)?;
                Self::RelationAdd {
                    kind: args.kind,
                    other: args.other,
                }
            }
            Operation::RelationRemove => {
                Self::RelationRemove(decode::<RemoveArguments>(&value)?.relation_id)
            }
        })
    }
    pub fn requires_target(&self) -> bool {
        !matches!(
            self,
            Self::Capabilities | Self::Metadata(_) | Self::List(_) | Self::Create(_)
        )
    }
    pub fn validate(&self, connection: &str) -> ContractResult<()> {
        let validate_action = |action| {
            IssueRequest {
                schema_version: ISSUE_CONTRACT_VERSION,
                connection: connection.into(),
                action,
            }
            .validate()
        };
        match self {
            Self::Capabilities | Self::Get => Ok(()),
            Self::Metadata(args) => validate_action(IssueAction::Metadata {
                categories: args.categories.clone(),
                page: args.page.clone(),
            }),
            Self::List(query) => validate_action(IssueAction::List {
                query: query.clone(),
            }),
            Self::Create(fields) => validate_action(IssueAction::Create {
                fields: fields.clone(),
            }),
            Self::Update(patch) => patch.validate(),
            Self::Transition(status) => status.validate(),
            Self::CommentsList(page) | Self::RelationsList(page) => page.validate(),
            Self::CommentAdd(body) if body.trim().is_empty() || body.contains('\0') => {
                Err("comment body must not be blank or contain NUL".into())
            }
            Self::CommentAdd(_) => Ok(()),
            Self::RelationAdd { other, .. } => other.validate_connection(connection),
            Self::RelationRemove(id) if id.trim().is_empty() || id.contains('\0') => {
                Err("relation ID must not be blank or contain NUL".into())
            }
            Self::RelationRemove(_) => Ok(()),
        }
    }
    pub fn bind(self, target: Option<IssueRef>) -> ContractResult<IssueAction> {
        if self.requires_target() != target.is_some() {
            return Err("operation target is missing or forbidden".into());
        }
        Ok(match self {
            Self::Capabilities => IssueAction::Capabilities,
            Self::Metadata(args) => IssueAction::Metadata {
                categories: args.categories,
                page: args.page,
            },
            Self::List(query) => IssueAction::List { query },
            Self::Create(fields) => IssueAction::Create { fields },
            Self::Get => IssueAction::Get {
                issue: target.expect("checked target"),
            },
            Self::Update(patch) => IssueAction::Update {
                issue: target.expect("checked target"),
                patch,
            },
            Self::Transition(status) => IssueAction::Transition {
                issue: target.expect("checked target"),
                status,
            },
            Self::CommentsList(page) => IssueAction::CommentsList {
                issue: target.expect("checked target"),
                page,
            },
            Self::CommentAdd(body) => IssueAction::CommentAdd {
                issue: target.expect("checked target"),
                body,
            },
            Self::RelationsList(page) => IssueAction::RelationsList {
                issue: target.expect("checked target"),
                page,
            },
            Self::RelationAdd { kind, other } => IssueAction::RelationAdd {
                issue: target.expect("checked target"),
                kind,
                other,
            },
            Self::RelationRemove(relation_id) => IssueAction::RelationRemove {
                issue: target.expect("checked target"),
                relation_id,
            },
        })
    }
}

/// Lexical declaration check only. Actual reads/writes still require the runtime
/// workspace port's no-symlink containment and exclusive publication checks.
pub fn validate_issue_path(value: &str, result: bool) -> ContractResult<()> {
    if result && !value.contains("{visit}") {
        return Err("result_file must include {visit} to prevent visit collisions".into());
    }
    let mut concrete = value.to_owned();
    for placeholder in ["{run}", "{token}", "{visit}"] {
        concrete = concrete.replace(placeholder, "identity");
    }
    if concrete.trim().is_empty()
        || concrete.contains(['\\', ':', '\0', '{', '}'])
        || concrete.chars().any(char::is_control)
        || concrete.starts_with('/')
        || concrete.ends_with('/')
        || concrete.split('/').any(|part| matches!(part, ".." | ""))
        || concrete == "."
    {
        return Err("issue file must be a project-relative path with only run/token/visit substitutions and no traversal".into());
    }
    Ok(())
}

pub fn validate_issue_declaration(node: &Node) -> ContractResult<()> {
    let Node::Issue {
        tracker,
        operation,
        target,
        arguments,
        request_file,
        result_file,
        context,
        ..
    } = node
    else {
        return Ok(());
    };
    let starting = matches!(
        target,
        Some(IssueTarget::Starting(StartingIssueTarget {
            starting_issue: true
        }))
    );
    if starting {
        if tracker != STARTING_CONNECTION {
            return Err(
                "starting issue target must explicitly select its source connection".into(),
            );
        }
    } else {
        validate_connection_name(tracker)?;
    }
    if arguments.is_some() && request_file.is_some() {
        return Err("arguments and request_file are mutually exclusive".into());
    }
    if let Some(path) = request_file {
        validate_issue_path(path, false)?;
    }
    if let Some(path) = result_file {
        validate_issue_path(path, true)?;
    }
    if let Some(target) = target {
        match target {
            IssueTarget::Literal(reference) => reference.validate_connection(tracker)?,
            IssueTarget::Context(selector)
                if selector.context == Context::Task && *context != Context::Task =>
            {
                return Err("current-task issue target requires task context".into());
            }
            IssueTarget::Context(_) => {}
            IssueTarget::Starting(selector) => {
                if !selector.starting_issue {
                    return Err("starting_issue selector must be true".into());
                }
            }
        }
    }
    if request_file.is_none() {
        let args = IssueArguments::decode(*operation, arguments.clone().unwrap_or_default())?;
        if !starting {
            args.validate(tracker)?;
        }
        if args.requires_target() != target.is_some() {
            return Err("operation target is missing or forbidden".into());
        }
        match target {
            Some(IssueTarget::Literal(reference)) => IssueRequest {
                schema_version: ISSUE_CONTRACT_VERSION,
                connection: tracker.clone(),
                action: args.bind(Some(reference.clone()))?,
            }
            .validate()?,
            None => IssueRequest {
                schema_version: ISSUE_CONTRACT_VERSION,
                connection: tracker.clone(),
                action: args.bind(None)?,
            }
            .validate()?,
            _ => {}
        }
    } else if matches!(
        operation,
        Operation::Capabilities | Operation::Metadata | Operation::List | Operation::Create
    ) && target.is_some()
    {
        return Err("operation target is forbidden".into());
    }
    Ok(())
}
