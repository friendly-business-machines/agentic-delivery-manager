//! Explicit native Linear GraphQL; data and credentials never become query text.
use super::{
    classification::*,
    http::*,
    integrations::*,
    rest::{NativeResult, fingerprint, invalid, reject, success, window},
    *,
};
use crate::runner::{issue_execution::IssueCallOutcome, ports::PortFuture};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
mod comments;
mod mutations;
mod relations;
pub const LINEAR_SOURCE: &str = "b797096f0d5a3a53c88e6203da9b657542e9d776";
pub const LINEAR_SCHEMA_SHA256: &str =
    "4dc7750383f906a7b772af021101c6a43b8976204b2c508361388f83441e0694";
const PAGE: &str = "pageInfo { hasNextPage endCursor }";
const ISSUE: &str = "id identifier title description team { id } state { id name team { id } } assignee { id name } labels(first:100) { nodes { id name team { id } } pageInfo { hasNextPage endCursor } } parent { id identifier team { id } } priority url";
pub struct LinearAdapter {
    client: Arc<HttpClient>,
}
fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn team<'a>(ctx: &'a TrackerContext<'_>) -> NativeResult<&'a str> {
    if let TrackerConnection::Linear { team, .. } = ctx.connection {
        Ok(team)
    } else {
        Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "Linear requires its frozen native team connection",
        ))
    }
}
fn issue_id<'a>(ctx: &TrackerContext<'_>, issue: &'a IssueRef) -> NativeResult<&'a str> {
    issue
        .validate_connection(&ctx.prepared.request.connection)
        .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "foreign Linear connection"))?;
    if issue.provider != Provider::Linear
        || issue.scope != ctx.connection.scope().map_err(|_| invalid(ctx))?
    {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "Linear reference leaves the configured native team",
        ));
    }
    if let NativeIssueId::Linear { id, .. } = &issue.native
        && uuid(id)
    {
        Ok(id)
    } else {
        Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "Linear execution needs the native issue UUID, not a display identifier",
        ))
    }
}
#[derive(Deserialize)]
struct Named {
    id: String,
    name: String,
}
impl Named {
    fn entry(self, ctx: &TrackerContext<'_>) -> NativeResult<MetadataEntry> {
        if !uuid(&self.id) || self.name.trim().is_empty() {
            return Err(invalid(ctx));
        }
        Ok(MetadataEntry {
            id: self.id,
            name: self.name,
        })
    }
}
#[derive(Clone, Deserialize, Serialize)]
struct TeamId {
    id: String,
}
#[derive(Clone, Deserialize)]
struct NativeRef {
    id: String,
    identifier: String,
    team: TeamId,
}
fn native_ref(ctx: &TrackerContext<'_>, native: NativeRef, frozen: bool) -> NativeResult<IssueRef> {
    if !uuid(&native.id) || !uuid(&native.team.id) || native.identifier.trim().is_empty() {
        return Err(invalid(ctx));
    }
    let same = native.team.id.eq_ignore_ascii_case(team(ctx)?);
    if frozen && !same {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "Linear cross-team relationship endpoints are not requalified into the frozen named team",
        ));
    }
    Ok(IssueRef {
        connection: ctx.prepared.request.connection.clone(),
        provider: Provider::Linear,
        scope: if same {
            ctx.connection.scope().map_err(|_| invalid(ctx))?
        } else {
            IssueScope::LinearTeam {
                team: native.team.id,
            }
        },
        native: NativeIssueId::Linear {
            id: native.id,
            identifier: Some(native.identifier),
        },
    })
}
#[derive(Deserialize)]
struct State {
    id: String,
    name: String,
    team: TeamId,
}
#[derive(Deserialize)]
struct Label {
    id: String,
    name: String,
    team: Option<TeamId>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    nodes: Vec<T>,
    page_info: PageInfo,
}
#[derive(Deserialize)]
struct NativeIssue {
    id: String,
    identifier: String,
    title: String,
    description: Option<String>,
    team: TeamId,
    state: State,
    assignee: Option<Named>,
    labels: Connection<Label>,
    parent: Option<NativeRef>,
    priority: f64,
    url: String,
}
fn after(
    ctx: &TrackerContext<'_>,
    request: &PageRequest,
    category: Option<MetadataKind>,
) -> NativeResult<Option<String>> {
    if let Some(cursor) = &request.continuation {
        if cursor.query_fingerprint != fingerprint(ctx, category)? {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "Linear cursor belongs to a different frozen query/team",
            ));
        }
        Ok(Some(cursor.opaque.clone()))
    } else {
        Ok(None)
    }
}
fn connection<T>(
    ctx: &TrackerContext<'_>,
    native: Connection<T>,
    request: &PageRequest,
    category: Option<MetadataKind>,
    search: bool,
) -> NativeResult<Page<T>> {
    if native.nodes.len() > request.size as usize {
        return Err(invalid(ctx));
    }
    let continuation = if native.page_info.has_next_page {
        let cursor = native
            .page_info
            .end_cursor
            .filter(|c| !c.trim().is_empty())
            .ok_or_else(|| invalid(ctx))?;
        if request
            .continuation
            .as_ref()
            .is_some_and(|c| c.opaque == cursor)
        {
            return Err(invalid(ctx));
        }
        Some(Continuation {
            opaque: cursor,
            query_fingerprint: fingerprint(ctx, category)?,
        })
    } else {
        None
    };
    Ok(Page {
        items: native.nodes,
        completeness: if search {
            Completeness::Incomplete {reason:"Linear search caps relevance candidates; its native connection is not an exhaustive matching-issue inventory".into()}
        } else if continuation.is_some() {
            Completeness::More
        } else {
            Completeness::Complete
        },
        continuation,
    })
}
impl LinearAdapter {
    pub fn new(client: Arc<HttpClient>) -> Self {
        Self { client }
    }
    async fn graphql(
        &self,
        ctx: &TrackerContext<'_>,
        query: String,
        variables: Value,
        role: RequestRole,
        root: Option<&str>,
    ) -> NativeResult<Value> {
        let target = self
            .client
            .scope()
            .endpoint(&[], &[])
            .map_err(|_| invalid(ctx))?;
        let request = HttpRequest::new(HttpMethod::Post, target)
            .json(&json!({"query":query,"variables":variables}))
            .map_err(|_| {
                reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "invalid Linear GraphQL payload",
                )
            })?;
        let reply = ctx
            .http(&self.client, request, role)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        if let HttpDecision::Finished(outcome) =
            classify_http(reply.context, &reply.response, &ctx.redactor())
        {
            return Err(outcome);
        }
        if reply.response.status() != 200 {
            return Err(invalid(ctx));
        }
        let native: Value =
            crate::run_store::decode(reply.response.body()).map_err(|_| invalid(ctx))?;
        if let Some(errors) = native
            .get("errors")
            .and_then(|v| v.as_array())
            .filter(|v| !v.is_empty())
        {
            let first = &errors[0];
            let kind = match first
                .get("extensions")
                .and_then(|v| v.get("type"))
                .and_then(|v| v.as_str())
            {
                Some("authentication error") => Some(ErrorKind::Authentication),
                Some("forbidden") => Some(ErrorKind::Permission),
                Some("ratelimited") => Some(ErrorKind::Throttled),
                Some("invalid input") => Some(ErrorKind::InvalidInput),
                Some("feature not accessible") => Some(ErrorKind::Unsupported),
                Some("usage limit exceeded") => Some(ErrorKind::Limit),
                _ => None,
            };
            if let Some(kind) = kind {
                if reply.context.prior_mutation
                    || role == RequestRole::Mutation
                        && (native.get("data").is_some_and(|d| !d.is_null())
                            || !matches!(
                                kind,
                                ErrorKind::Authentication
                                    | ErrorKind::Permission
                                    | ErrorKind::Throttled
                                    | ErrorKind::Unsupported
                            ))
                {
                    return Err(uncertain(
                        "Linear partial mutation errors leave effects unresolved",
                        &ctx.redactor(),
                    ));
                }
                let message = first
                    .get("extensions")
                    .and_then(|v| v.get("userPresentableMessage"))
                    .and_then(|v| v.as_str())
                    .or_else(|| first.get("message").and_then(|v| v.as_str()))
                    .unwrap_or("Linear rejected the GraphQL operation");
                return Err(failure(
                    ctx.prepared.request.action.operation(),
                    kind,
                    None,
                    message.into(),
                    true,
                    &ctx.redactor(),
                ));
            }
        }
        graphql_data(reply.context, &reply.response, root, &ctx.redactor())
    }
    fn record(&self, ctx: &TrackerContext<'_>, value: Value) -> NativeResult<IssueRecord> {
        if value.get("description").is_none()
            || value.get("assignee").is_none()
            || value.get("parent").is_none()
        {
            return Err(invalid(ctx));
        }
        let row: NativeIssue = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        let scope = team(ctx)?;
        if !uuid(&row.id)
            || row.identifier.trim().is_empty()
            || !row.team.id.eq_ignore_ascii_case(scope)
            || !uuid(&row.state.id)
            || !uuid(&row.state.team.id)
            || row.state.name.trim().is_empty()
            || row.labels.nodes.len() > 100
        {
            return Err(invalid(ctx));
        }
        let mut provider_data = BTreeMap::from([
            ("priority".into(), json!(row.priority)),
            ("url".into(), row.url.into()),
            ("state_team_id".into(), row.state.team.id.into()),
        ]);
        let parent = match row.parent {
            Some(parent) => {
                serde_json::to_value(native_ref(ctx, parent, false)?).map_err(|_| invalid(ctx))?
            }
            None => Value::Null,
        };
        provider_data.insert("parent".into(), parent);
        if row.labels.page_info.has_next_page {
            provider_data.insert("labels_incomplete".into(), true.into());
        }
        let mut labels = Vec::new();
        for label in row.labels.nodes {
            if label.team.as_ref().is_some_and(|t| !uuid(&t.id)) {
                return Err(invalid(ctx));
            }
            labels.push(
                Named {
                    id: label.id,
                    name: label.name,
                }
                .entry(ctx)?,
            );
        }
        Ok(IssueRecord {
            reference: IssueRef {
                connection: ctx.prepared.request.connection.clone(),
                provider: Provider::Linear,
                scope: ctx.connection.scope().map_err(|_| invalid(ctx))?,
                native: NativeIssueId::Linear {
                    id: row.id,
                    identifier: Some(row.identifier),
                },
            },
            title: row.title,
            description: row.description,
            status: NativeStatus {
                id: Some(row.state.id),
                name: Some(row.state.name),
            },
            labels,
            assignees: row
                .assignee
                .map(|u| u.entry(ctx))
                .transpose()?
                .into_iter()
                .collect(),
            provider_data,
        })
    }
    async fn get(&self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<IssueRecord> {
        let id = issue_id(ctx, issue)?;
        let query = format!("query AdmIssue($id:String!) {{ issue(id:$id) {{ {ISSUE} }} }}");
        let data = self
            .graphql(ctx, query, json!({"id":id}), RequestRole::Read, None)
            .await?;
        let record = self.record(ctx, data.get("issue").cloned().ok_or_else(|| invalid(ctx))?)?;
        if !matches!(&record.reference.native,NativeIssueId::Linear {id:actual,..} if actual.eq_ignore_ascii_case(id))
        {
            return Err(invalid(ctx));
        }
        Ok(record)
    }
    async fn list(
        &self,
        ctx: &TrackerContext<'_>,
        query: &IssueQuery,
    ) -> NativeResult<IssueCallOutcome> {
        let scope = team(ctx)?;
        let cursor = after(ctx, &query.page, None)?;
        let mut filter = json!({"team":{"id":{"eq":scope}}});
        if !query.statuses.is_empty() {
            let mut states = Vec::new();
            for status in &query.statuses {
                let mut state = serde_json::Map::new();
                if let Some(id) = &status.id {
                    if !uuid(id) {
                        return Err(reject(
                            ctx,
                            ErrorKind::InvalidInput,
                            "Linear state IDs are UUIDs",
                        ));
                    }
                    state.insert("id".into(), json!({"eq":id}));
                }
                if let Some(name) = &status.name {
                    state.insert("name".into(), json!({"eq":name}));
                }
                states.push(json!({"state":state}));
            }
            filter["or"] = states.into();
        }
        let mut labels = Vec::new();
        for label in &query.labels {
            if !uuid(label) {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "Linear label filtering uses native UUIDs, not names",
                ));
            }
            labels.push(json!({"labels":{"some":{"id":{"eq":label}}}}));
        }
        if !labels.is_empty() {
            filter["and"] = labels.into();
        }
        if !query.assignees.is_empty() {
            if query.assignees.iter().any(|id| !uuid(id)) {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "Linear assignee filtering uses native user UUIDs",
                ));
            }
            filter["assignee"] = json!({"id":{"in":query.assignees}});
        }
        if let Some(parent) = &query.parent {
            filter["parent"] = json!({"id":{"eq":issue_id(ctx,parent)?}});
        }
        let search = query.text.is_some();
        let (document, variables, root) = if let Some(text) = &query.text {
            if text.is_empty() || text.chars().count() > 1024 {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "Linear search terms must have 1..1024 characters",
                ));
            }
            (
                format!(
                    "query AdmSearch($term:String!,$team:String!,$filter:IssueFilter!,$first:Int!,$after:String) {{ searchIssues(term:$term,teamId:$team,filter:$filter,first:$first,after:$after,includeArchived:false) {{ nodes {{ {ISSUE} }} {PAGE} }} }}"
                ),
                json!({"term":text,"team":scope,"filter":filter,"first":query.page.size,"after":cursor}),
                "searchIssues",
            )
        } else {
            (
                format!(
                    "query AdmIssues($filter:IssueFilter!,$first:Int!,$after:String) {{ issues(filter:$filter,first:$first,after:$after,includeArchived:false) {{ nodes {{ {ISSUE} }} {PAGE} }} }}"
                ),
                json!({"filter":filter,"first":query.page.size,"after":cursor}),
                "issues",
            )
        };
        let data = self
            .graphql(ctx, document, variables, RequestRole::Read, None)
            .await?;
        let native: Connection<Value> =
            serde_json::from_value(data.get(root).cloned().ok_or_else(|| invalid(ctx))?)
                .map_err(|_| invalid(ctx))?;
        let page = connection(ctx, native, &query.page, None, search)?;
        let items = page
            .items
            .into_iter()
            .map(|row| self.record(ctx, row))
            .collect::<NativeResult<Vec<_>>>()?;
        Ok(success(
            ctx,
            ResultData::Issues(Page {
                items,
                continuation: page.continuation,
                completeness: page.completeness,
            }),
        ))
    }
    async fn metadata(
        &self,
        ctx: &TrackerContext<'_>,
        categories: &[MetadataKind],
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        if categories.len() != 1 && request.continuation.is_some() {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "follow a Linear category cursor with that category alone",
            ));
        }
        let mut result = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            if matches!(category, MetadataKind::Fields | MetadataKind::Relationships) {
                let names = if *category == MetadataKind::Fields {
                    vec!["title", "description", "stateId", "labelIds", "assigneeId"]
                } else {
                    vec!["blocks", "related", "parentId"]
                };
                if names.is_empty() {
                    result
                        .unavailable
                        .insert(*category, "Linear relationship stage is pending".into());
                    continue;
                }
                result.categories.insert(
                    *category,
                    window(
                        ctx,
                        names
                            .into_iter()
                            .map(|name| MetadataEntry {
                                id: name.into(),
                                name: name.into(),
                            })
                            .collect(),
                        request,
                        *category,
                    )?,
                );
                continue;
            }
            let cursor = after(ctx, request, Some(*category))?;
            let scope = team(ctx)?;
            let field = match category {
                MetadataKind::Statuses => "states",
                MetadataKind::Labels => "labels",
                MetadataKind::Assignees => "members",
                _ => unreachable!(),
            };
            let document = format!(
                "query AdmMetadata($team:String!,$first:Int!,$after:String) {{ team(id:$team) {{ id {field}(first:$first,after:$after) {{ nodes {{ id name }} {PAGE} }} }} }}"
            );
            let data = self
                .graphql(
                    ctx,
                    document,
                    json!({"team":scope,"first":request.size,"after":cursor}),
                    RequestRole::Read,
                    None,
                )
                .await?;
            let row = data.get("team").ok_or_else(|| invalid(ctx))?;
            if !row
                .get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.eq_ignore_ascii_case(scope))
            {
                return Err(invalid(ctx));
            }
            let native: Connection<Named> =
                serde_json::from_value(row.get(field).cloned().ok_or_else(|| invalid(ctx))?)
                    .map_err(|_| invalid(ctx))?;
            let page = connection(ctx, native, request, Some(*category), false)?;
            let items = page
                .items
                .into_iter()
                .map(|entry| entry.entry(ctx))
                .collect::<NativeResult<Vec<_>>>()?;
            result.categories.insert(
                *category,
                Page {
                    items,
                    continuation: page.continuation,
                    completeness: page.completeness,
                },
            );
        }
        Ok(success(ctx, ResultData::Metadata(result)))
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        team(ctx)?;
        match &ctx.prepared.request.action {
            IssueAction::Capabilities => Ok(success(ctx, ResultData::Capabilities(capabilities()))),
            IssueAction::Metadata { categories, page } => {
                self.metadata(ctx, categories, page).await
            }
            IssueAction::Get { issue } => Ok(success(
                ctx,
                ResultData::Issue(Box::new(self.get(ctx, issue).await?)),
            )),
            IssueAction::List { query } => self.list(ctx, query).await,
            IssueAction::Create { fields } => self.create(ctx, fields).await,
            IssueAction::Update { issue, patch } => self.update(ctx, issue, patch).await,
            IssueAction::Transition { issue, status } => self.transition(ctx, issue, status).await,
            IssueAction::CommentsList { issue, page } => self.comments_list(ctx, issue, page).await,
            IssueAction::CommentAdd { issue, body } => self.comment_add(ctx, issue, body).await,
            IssueAction::RelationsList { issue, page } => {
                self.relations_list(ctx, issue, page).await
            }
            IssueAction::RelationAdd { issue, kind, other } => {
                self.relation_add(ctx, issue, *kind, other).await
            }
            IssueAction::RelationRemove { issue, relation_id } => {
                self.relation_remove(ctx, issue, relation_id).await
            }
        }
    }
}
impl TrackerAdapter for LinearAdapter {
    // Read futures own the HTTP exchange; no retained native process scope.
    fn cancel_read(&self, _epoch: String, _read: String) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn provider(&self) -> Provider {
        Provider::Linear
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|e| e)) })
    }
}
fn support(implemented: bool) -> Support {
    Support {
        implemented,
        availability: if implemented {
            Availability::Unknown {
                reason: "native team, schema, permissions, and authentication must be available"
                    .into(),
            }
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!("official Linear schema {LINEAR_SOURCE}; SHA-256 {LINEAR_SCHEMA_SHA256}"),
    }
}
fn capabilities() -> Capabilities {
    Capabilities {
        operations: Operation::ALL
            .into_iter()
            .map(|op| {
                (
                    op,
                    support(matches!(
                        op,
                        Operation::Capabilities
                            | Operation::Metadata
                            | Operation::List
                            | Operation::Get
                            | Operation::Create
                            | Operation::Update
                            | Operation::Transition
                            | Operation::CommentsList
                            | Operation::CommentAdd
                            | Operation::RelationsList
                            | Operation::RelationAdd
                            | Operation::RelationRemove
                    )),
                )
            })
            .collect(),
        fields: [
            (
                Operation::Create,
                vec![
                    ("title", true),
                    ("description", true),
                    ("status.id", true),
                    ("status.name", true),
                    ("labels", true),
                    ("assignees.single", true),
                    ("assignees.multiple", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Update,
                vec![
                    ("title", true),
                    ("description", true),
                    ("description.clear.empty_string", true),
                    ("description.clear.null", false),
                    ("labels.set", true),
                    ("labels.delta", true),
                    ("assignees.set", true),
                    ("assignees.delta", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Transition,
                vec![("status.id", true), ("status.name", true)],
            ),
        ]
        .into_iter()
        .map(|(op, fields)| {
            (
                op,
                fields
                    .into_iter()
                    .map(|(name, yes)| (name.into(), support(yes)))
                    .collect(),
            )
        })
        .collect(),
        filters: ["text", "statuses", "labels", "assignees", "parent"]
            .into_iter()
            .map(|key| (key.into(), support(true)))
            .collect(),
        relationships: [
            RelationshipKind::BlockedBy,
            RelationshipKind::Related,
            RelationshipKind::ChildOf,
        ]
        .into_iter()
        .map(|kind| (kind, support(true)))
        .collect(),
    }
}
