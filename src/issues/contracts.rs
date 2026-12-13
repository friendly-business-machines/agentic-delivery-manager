use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type ContractResult<T> = Result<T, String>;
pub const ISSUE_CONTRACT_VERSION: u32 = 1;

fn nonempty(value: &str, what: &str) -> ContractResult<()> {
    if value.trim().is_empty() || value.contains('\0') {
        return Err(format!("{what} must not be blank or contain NUL"));
    }
    Ok(())
}
fn unique(values: &[String], what: &str) -> ContractResult<()> {
    let mut seen = BTreeSet::new();
    for value in values {
        nonempty(value, what)?;
        if !seen.insert(value) {
            return Err(format!("duplicate {what}"));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    BacklogMd,
    Beads,
    Github,
    Linear,
    Gitlab,
    Gitea,
}

/// A provider scope is not an issue identifier or an authentication destination.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueScope {
    Repository { owner: String, repository: String },
    GitlabProject { project: String },
    LinearTeam { team: String },
    LocalProject { root: String },
}
impl IssueScope {
    pub fn validate(&self, provider: Provider) -> ContractResult<()> {
        match (provider, self) {
            (Provider::Github | Provider::Gitea, Self::Repository { owner, repository }) => {
                nonempty(owner, "repository owner")?;
                nonempty(repository, "repository name")
            }
            (Provider::Gitlab, Self::GitlabProject { project }) => nonempty(project, "project"),
            (Provider::Linear, Self::LinearTeam { team }) => nonempty(team, "team"),
            (Provider::BacklogMd | Provider::Beads, Self::LocalProject { root }) => {
                nonempty(root, "local project root")
            }
            _ => Err("issue scope does not match provider".into()),
        }
    }
}

/// Keep repository-local numbers, global API IDs, and display names distinct.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeIssueId {
    Local {
        id: String,
    },
    Number {
        number: u64,
        api_id: Option<String>,
    },
    Linear {
        id: String,
        identifier: Option<String>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueRef {
    pub connection: String,
    pub provider: Provider,
    pub scope: IssueScope,
    pub native: NativeIssueId,
}
impl IssueRef {
    pub fn validate(&self) -> ContractResult<()> {
        nonempty(&self.connection, "connection")?;
        self.scope.validate(self.provider)?;
        match (&self.provider, &self.native) {
            (Provider::BacklogMd | Provider::Beads, NativeIssueId::Local { id }) => {
                nonempty(id, "native issue ID")
            }
            (
                Provider::Github | Provider::Gitlab | Provider::Gitea,
                NativeIssueId::Number { number, api_id },
            ) => {
                if *number == 0 {
                    return Err("issue number must be positive".into());
                }
                if let Some(id) = api_id {
                    nonempty(id, "API issue ID")?;
                }
                Ok(())
            }
            (Provider::Linear, NativeIssueId::Linear { id, identifier }) => {
                nonempty(id, "API issue ID")?;
                if let Some(value) = identifier {
                    nonempty(value, "display issue identifier")?;
                }
                Ok(())
            }
            _ => Err("native issue identity does not match provider".into()),
        }
    }
    pub fn validate_connection(&self, connection: &str) -> ContractResult<()> {
        self.validate()?;
        if self.connection != connection {
            return Err("issue reference belongs to another connection".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Capabilities,
    Metadata,
    List,
    Get,
    Create,
    Update,
    Transition,
    CommentsList,
    CommentAdd,
    RelationsList,
    RelationAdd,
    RelationRemove,
}
impl Operation {
    pub const ALL: [Self; 12] = [
        Self::Capabilities,
        Self::Metadata,
        Self::List,
        Self::Get,
        Self::Create,
        Self::Update,
        Self::Transition,
        Self::CommentsList,
        Self::CommentAdd,
        Self::RelationsList,
        Self::RelationAdd,
        Self::RelationRemove,
    ];
    pub fn is_collection(self) -> bool {
        matches!(self, Self::List | Self::CommentsList | Self::RelationsList)
    }
    pub fn is_mutation(self) -> bool {
        matches!(
            self,
            Self::Create
                | Self::Update
                | Self::Transition
                | Self::CommentAdd
                | Self::RelationAdd
                | Self::RelationRemove
        )
    }
    pub fn outcomes(self) -> Vec<Outcome> {
        let mut outcomes = vec![
            Outcome::Succeeded,
            Outcome::NotFound,
            Outcome::Unsupported,
            Outcome::Conflict,
            Outcome::Failed,
        ];
        if self.is_collection() {
            outcomes.push(Outcome::Empty);
        }
        outcomes
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    NotFound,
    Unsupported,
    Conflict,
    Failed,
    Empty,
}
impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::NotFound => "not_found",
            Self::Unsupported => "unsupported",
            Self::Conflict => "conflict",
            Self::Failed => "failed",
            Self::Empty => "empty",
        }
    }
}

/// There is deliberately no universal open/in-progress/done enumeration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStatus {
    pub id: Option<String>,
    pub name: Option<String>,
}
impl NativeStatus {
    pub fn validate(&self) -> ContractResult<()> {
        if self.id.is_none() && self.name.is_none() {
            return Err("native status needs an ID or name".into());
        }
        for value in [&self.id, &self.name].into_iter().flatten() {
            nonempty(value, "native status")?;
        }
        Ok(())
    }
}

/// Omission, clearing, and setting are different operations, even for nullable fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "change",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum FieldPatch<T> {
    #[default]
    Omitted,
    Clear,
    Set(T),
}
impl<T> FieldPatch<T> {
    pub fn is_omitted(&self) -> bool {
        matches!(self, Self::Omitted)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum CollectionPatch {
    Set {
        values: Vec<String>,
    },
    Delta {
        add: Vec<String>,
        remove: Vec<String>,
    },
}
impl CollectionPatch {
    pub fn validate(&self) -> ContractResult<()> {
        match self {
            Self::Set { values } => unique(values, "collection value"),
            Self::Delta { add, remove } => {
                unique(add, "added value")?;
                unique(remove, "removed value")?;
                if add.iter().any(|value| remove.contains(value)) {
                    return Err("cannot both add and remove the same value".into());
                }
                if add.is_empty() && remove.is_empty() {
                    return Err("collection delta must not be empty".into());
                }
                Ok(())
            }
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssuePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "FieldPatch::is_omitted")]
    pub description: FieldPatch<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<CollectionPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignees: Option<CollectionPatch>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_fields: BTreeMap<String, FieldPatch<Value>>,
}
impl IssuePatch {
    pub fn validate(&self) -> ContractResult<()> {
        if self == &Self::default() {
            return Err("issue update must change at least one field".into());
        }
        if let Some(title) = &self.title {
            nonempty(title, "title")?;
        }
        for patch in [&self.labels, &self.assignees].into_iter().flatten() {
            patch.validate()?;
        }
        for (name, patch) in &self.provider_fields {
            nonempty(name, "provider field name")?;
            if patch.is_omitted() {
                return Err("provider field patch must not be omitted".into());
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateFields {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<NativeStatus>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    #[serde(default)]
    pub provider_fields: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Continuation {
    /// An adapter-owned cursor, never a URL to follow without destination checks.
    pub opaque: String,
    /// Bound to the connection, operation, scope, and filter fingerprint.
    pub query_fingerprint: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageRequest {
    #[serde(default = "default_page_size")]
    pub size: u32,
    #[serde(default)]
    pub continuation: Option<Continuation>,
}
fn default_page_size() -> u32 {
    100
}
impl Default for PageRequest {
    fn default() -> Self {
        Self {
            size: 100,
            continuation: None,
        }
    }
}
impl PageRequest {
    pub fn validate(&self) -> ContractResult<()> {
        if self.size == 0 || self.size > 100 {
            return Err("page size must be 1..100".into());
        }
        if let Some(cursor) = &self.continuation {
            nonempty(&cursor.opaque, "continuation")?;
            nonempty(&cursor.query_fingerprint, "query fingerprint")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueQuery {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub statuses: Vec<NativeStatus>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    #[serde(default)]
    pub parent: Option<IssueRef>,
    #[serde(default)]
    pub page: PageRequest,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipKind {
    BlockedBy,
    Related,
    ChildOf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueAction {
    Capabilities,
    Metadata {
        categories: Vec<MetadataKind>,
        page: PageRequest,
    },
    List {
        query: IssueQuery,
    },
    Get {
        issue: IssueRef,
    },
    Create {
        fields: CreateFields,
    },
    Update {
        issue: IssueRef,
        patch: IssuePatch,
    },
    Transition {
        issue: IssueRef,
        status: NativeStatus,
    },
    CommentsList {
        issue: IssueRef,
        page: PageRequest,
    },
    CommentAdd {
        issue: IssueRef,
        body: String,
    },
    RelationsList {
        issue: IssueRef,
        page: PageRequest,
    },
    /// BlockedBy means `issue` depends on `other`; ChildOf means `other` is its parent.
    RelationAdd {
        issue: IssueRef,
        kind: RelationshipKind,
        other: IssueRef,
    },
    RelationRemove {
        issue: IssueRef,
        relation_id: String,
    },
}
impl IssueAction {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Capabilities => Operation::Capabilities,
            Self::Metadata { .. } => Operation::Metadata,
            Self::List { .. } => Operation::List,
            Self::Get { .. } => Operation::Get,
            Self::Create { .. } => Operation::Create,
            Self::Update { .. } => Operation::Update,
            Self::Transition { .. } => Operation::Transition,
            Self::CommentsList { .. } => Operation::CommentsList,
            Self::CommentAdd { .. } => Operation::CommentAdd,
            Self::RelationsList { .. } => Operation::RelationsList,
            Self::RelationAdd { .. } => Operation::RelationAdd,
            Self::RelationRemove { .. } => Operation::RelationRemove,
        }
    }
    pub fn target(&self) -> Option<&IssueRef> {
        match self {
            Self::Get { issue }
            | Self::Update { issue, .. }
            | Self::Transition { issue, .. }
            | Self::CommentsList { issue, .. }
            | Self::CommentAdd { issue, .. }
            | Self::RelationsList { issue, .. }
            | Self::RelationAdd { issue, .. }
            | Self::RelationRemove { issue, .. } => Some(issue),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueRequest {
    pub schema_version: u32,
    pub connection: String,
    pub action: IssueAction,
}
impl IssueRequest {
    pub fn validate(&self) -> ContractResult<()> {
        if self.schema_version != ISSUE_CONTRACT_VERSION {
            return Err("unsupported issue request version".into());
        }
        nonempty(&self.connection, "connection")?;
        if let Some(issue) = self.action.target() {
            issue.validate_connection(&self.connection)?;
        }
        match &self.action {
            IssueAction::Capabilities | IssueAction::Get { .. } => Ok(()),
            IssueAction::Metadata { categories, page } => {
                if categories.is_empty()
                    || categories.iter().collect::<BTreeSet<_>>().len() != categories.len()
                {
                    return Err("metadata categories must be nonempty and unique".into());
                }
                page.validate()
            }
            IssueAction::List { query } => {
                query.page.validate()?;
                for status in &query.statuses {
                    status.validate()?;
                }
                unique(&query.labels, "query label")?;
                unique(&query.assignees, "query assignee")?;
                if let Some(parent) = &query.parent {
                    parent.validate_connection(&self.connection)?;
                }
                Ok(())
            }
            IssueAction::Create { fields } => {
                nonempty(&fields.title, "title")?;
                if let Some(status) = &fields.status {
                    status.validate()?;
                }
                unique(&fields.labels, "label")?;
                unique(&fields.assignees, "assignee")?;
                for key in fields.provider_fields.keys() {
                    nonempty(key, "provider field name")?;
                }
                Ok(())
            }
            IssueAction::Update { patch, .. } => patch.validate(),
            IssueAction::Transition { status, .. } => status.validate(),
            IssueAction::CommentsList { page, .. } | IssueAction::RelationsList { page, .. } => {
                page.validate()
            }
            IssueAction::CommentAdd { body, .. } => nonempty(body, "comment body"),
            IssueAction::RelationAdd { issue, other, .. } => {
                other.validate_connection(&self.connection)?;
                if issue.provider != other.provider {
                    return Err("cross-provider relationship is unsupported".into());
                }
                // Optional API IDs cannot make a self-edge into a distinct issue.
                let same_native = match (&issue.native, &other.native) {
                    (
                        NativeIssueId::Number { number: a, .. },
                        NativeIssueId::Number { number: b, .. },
                    ) => a == b,
                    (NativeIssueId::Linear { id: a, .. }, NativeIssueId::Linear { id: b, .. }) => {
                        a == b
                    }
                    (NativeIssueId::Local { id: a }, NativeIssueId::Local { id: b }) => a == b,
                    _ => false,
                };
                if issue.scope == other.scope && same_native {
                    return Err("self relationship is invalid".into());
                }
                Ok(())
            }
            IssueAction::RelationRemove { relation_id, .. } => nonempty(relation_id, "relation ID"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Availability {
    Available,
    Unavailable { reason: String },
    Unknown { reason: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Support {
    pub implemented: bool,
    pub availability: Availability,
    pub evidence: String,
}
impl Support {
    pub fn validate(&self) -> ContractResult<()> {
        nonempty(&self.evidence, "capability evidence")?;
        if !self.implemented && matches!(self.availability, Availability::Available) {
            return Err("unimplemented capability cannot be available".into());
        }
        if let Availability::Unavailable { reason } | Availability::Unknown { reason } =
            &self.availability
        {
            nonempty(reason, "capability reason")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub operations: BTreeMap<Operation, Support>,
    pub fields: BTreeMap<Operation, BTreeMap<String, Support>>,
    pub filters: BTreeMap<String, Support>,
    pub relationships: BTreeMap<RelationshipKind, Support>,
}
impl Capabilities {
    pub fn validate(&self) -> ContractResult<()> {
        if Operation::ALL
            .iter()
            .any(|op| !self.operations.contains_key(op))
        {
            return Err("capabilities must describe every operation".into());
        }
        for support in self
            .operations
            .values()
            .chain(self.fields.values().flat_map(|v| v.values()))
            .chain(self.filters.values())
            .chain(self.relationships.values())
        {
            support.validate()?;
        }
        Ok(())
    }
    /// Absence of a field is not permission to discard it during a write.
    pub fn field(&self, operation: Operation, field: &str) -> Option<&Support> {
        self.fields.get(&operation)?.get(field)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataKind {
    Statuses,
    Labels,
    Assignees,
    Fields,
    Relationships,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataEntry {
    pub id: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub categories: BTreeMap<MetadataKind, Page<MetadataEntry>>,
    pub unavailable: BTreeMap<MetadataKind, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Completeness {
    Complete,
    More,
    Incomplete { reason: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub continuation: Option<Continuation>,
    pub completeness: Completeness,
}
impl<T> Page<T> {
    pub fn validate(&self) -> ContractResult<()> {
        if self.items.len() > 100 {
            return Err("page exceeds 100 items".into());
        }
        match (&self.completeness, &self.continuation) {
            (Completeness::Complete, Some(_)) | (Completeness::More, None) => {
                return Err("page completeness contradicts continuation".into());
            }
            (Completeness::Incomplete { reason }, _) => nonempty(reason, "incomplete page reason")?,
            _ => {}
        }
        if let Some(cursor) = &self.continuation {
            nonempty(&cursor.opaque, "continuation")?;
            nonempty(&cursor.query_fingerprint, "query fingerprint")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueRecord {
    pub reference: IssueRef,
    pub title: String,
    pub description: Option<String>,
    pub status: NativeStatus,
    pub labels: Vec<MetadataEntry>,
    pub assignees: Vec<MetadataEntry>,
    /// A bounded, adapter-allowlisted projection, not a raw API response.
    pub provider_data: BTreeMap<String, Value>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub issue: IssueRef,
    pub id: Option<String>,
    pub body: String,
    pub author: Option<MetadataEntry>,
    pub created_at: Option<String>,
    pub system: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relationship {
    pub id: String,
    pub issue: IssueRef,
    pub kind: RelationshipKind,
    pub other: IssueRef,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    InvalidInput,
    Authentication,
    Permission,
    NotFoundOrInaccessible,
    Unsupported,
    Conflict,
    Throttled,
    Transport,
    Protocol,
    Limit,
    UnsupportedVersion,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueError {
    pub kind: ErrorKind,
    pub code: Option<String>,
    /// Only sanitized, bounded text may cross the persistence boundary.
    pub message: String,
}
impl IssueError {
    pub fn outcome(&self) -> Outcome {
        match self.kind {
            ErrorKind::NotFoundOrInaccessible => Outcome::NotFound,
            ErrorKind::Unsupported => Outcome::Unsupported,
            ErrorKind::Conflict => Outcome::Conflict,
            _ => Outcome::Failed,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ResultData {
    None,
    Issue(Box<IssueRecord>),
    Issues(Page<IssueRecord>),
    Comment(Comment),
    Comments(Page<Comment>),
    Relationship(Relationship),
    Relationships(Page<Relationship>),
    Capabilities(Capabilities),
    Metadata(Metadata),
    Acknowledgement { reference: Option<IssueRef> },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueResult {
    pub schema_version: u32,
    pub operation: Operation,
    pub outcome: Outcome,
    pub data: ResultData,
    pub error: Option<IssueError>,
}
fn validate_entry(entry: &MetadataEntry) -> ContractResult<()> {
    nonempty(&entry.id, "metadata ID")?;
    nonempty(&entry.name, "metadata name")
}
fn validate_issue(issue: &IssueRecord) -> ContractResult<()> {
    issue.reference.validate()?;
    nonempty(&issue.title, "issue title")?;
    issue.status.validate()?;
    for entry in issue.labels.iter().chain(&issue.assignees) {
        validate_entry(entry)?;
    }
    Ok(())
}
fn validate_comment(comment: &Comment) -> ContractResult<()> {
    comment.issue.validate()?;
    nonempty(&comment.body, "comment body")?;
    if let Some(id) = &comment.id {
        nonempty(id, "comment ID")?;
    }
    if let Some(author) = &comment.author {
        validate_entry(author)?;
    }
    Ok(())
}
fn validate_relationship(relation: &Relationship) -> ContractResult<()> {
    nonempty(&relation.id, "relationship ID")?;
    IssueRequest {
        schema_version: ISSUE_CONTRACT_VERSION,
        connection: relation.issue.connection.clone(),
        action: IssueAction::RelationAdd {
            issue: relation.issue.clone(),
            kind: relation.kind,
            other: relation.other.clone(),
        },
    }
    .validate()
}
impl IssueResult {
    pub fn validate(&self) -> ContractResult<()> {
        if self.schema_version != ISSUE_CONTRACT_VERSION {
            return Err("unsupported issue result version".into());
        }
        if !self.operation.outcomes().contains(&self.outcome) {
            return Err("outcome is invalid for operation".into());
        }
        if let Some(error) = &self.error {
            nonempty(&error.message, "error message")?;
            if error.outcome() != self.outcome || self.data != ResultData::None {
                return Err("error, outcome, and result data disagree".into());
            }
            return Ok(());
        }
        if !matches!(self.outcome, Outcome::Succeeded | Outcome::Empty) {
            return Err("unsuccessful result needs a diagnostic".into());
        }
        let count = match (&self.operation, &self.data) {
            (Operation::Capabilities, ResultData::Capabilities(value)) => {
                value.validate()?;
                None
            }
            (Operation::Metadata, ResultData::Metadata(value)) => {
                for (key, page) in &value.categories {
                    if value.unavailable.contains_key(key) {
                        return Err("metadata is both available and unavailable".into());
                    }
                    page.validate()?;
                    for entry in &page.items {
                        validate_entry(entry)?;
                    }
                }
                for reason in value.unavailable.values() {
                    nonempty(reason, "unavailable metadata reason")?;
                }
                None
            }
            (Operation::List, ResultData::Issues(page)) => {
                page.validate()?;
                for issue in &page.items {
                    validate_issue(issue)?;
                }
                Some(page.items.len())
            }
            (Operation::CommentsList, ResultData::Comments(page)) => {
                page.validate()?;
                for comment in &page.items {
                    validate_comment(comment)?;
                }
                Some(page.items.len())
            }
            (Operation::RelationsList, ResultData::Relationships(page)) => {
                page.validate()?;
                for relation in &page.items {
                    validate_relationship(relation)?;
                }
                Some(page.items.len())
            }
            (
                Operation::Get | Operation::Create | Operation::Update | Operation::Transition,
                ResultData::Issue(issue),
            ) => {
                validate_issue(issue)?;
                None
            }
            (Operation::CommentAdd, ResultData::Comment(comment)) => {
                validate_comment(comment)?;
                None
            }
            (Operation::RelationAdd, ResultData::Relationship(relation)) => {
                validate_relationship(relation)?;
                None
            }
            (
                Operation::Update | Operation::Transition | Operation::RelationRemove,
                ResultData::Acknowledgement { reference },
            ) => {
                if let Some(reference) = reference {
                    reference.validate()?;
                }
                None
            }
            _ => return Err("result data does not match operation".into()),
        };
        if let Some(count) = count
            && (self.outcome == Outcome::Empty) != (count == 0)
        {
            return Err("collection contents contradict empty outcome".into());
        }
        Ok(())
    }
}

/// Unknown effects cannot be represented as a routable failure. This is evidence,
/// not a completion and not permission to retry, even for apparently idempotent calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueEvidence {
    Confirmed { result: Box<IssueResult> },
    Uncertain { reason: String },
}
impl IssueEvidence {
    pub fn outcome(&self) -> Option<Outcome> {
        match self {
            Self::Confirmed { result } => Some(result.outcome),
            Self::Uncertain { .. } => None,
        }
    }
}
