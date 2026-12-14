//! Direct scoped GitHub REST adapter. No `gh`, login, or default live client.
use super::{classification::RequestRole, http::*, integrations::*, rest::*, *};
use crate::runner::{issue_execution::IssueCallOutcome, ports::PortFuture};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Arc};
mod comments;
mod mutations;
mod relations;
pub const GITHUB_API_VERSION: &str = "2026-03-10";
pub const GITHUB_SOURCE: &str = "0c949b6ae5e662b4f8bbb697f0a73bb543e400fc";
pub struct GithubAdapter {
    client: Arc<HttpClient>,
}
impl GithubAdapter {
    pub fn new(client: Arc<HttpClient>) -> Self {
        Self { client }
    }
    fn target(
        &self,
        ctx: &TrackerContext<'_>,
        tail: &[&str],
        query: &[(String, String)],
    ) -> NativeResult<HttpTarget> {
        let (owner, repo) = repository(ctx)?;
        let mut path = vec!["repos", owner, repo];
        path.extend_from_slice(tail);
        self.client.scope().endpoint(&path, query).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid scoped GitHub endpoint",
            )
        })
    }
    async fn read(&self, ctx: &TrackerContext<'_>, target: HttpTarget) -> NativeResult<JsonReply> {
        let request = HttpRequest::new(HttpMethod::Get, target)
            .github_version(GITHUB_API_VERSION)
            .unwrap();
        exchange(ctx, &self.client, request, RequestRole::Read).await
    }
    fn url_matches(&self, ctx: &TrackerContext<'_>, actual: &str, tail: &[&str]) -> bool {
        let Ok(expected) = self.target(ctx, tail, &[]) else {
            return false;
        };
        let (Ok(expected), Ok(actual)) =
            (url::Url::parse(expected.as_str()), url::Url::parse(actual))
        else {
            return false;
        };
        if expected.origin() != actual.origin()
            || actual.query().is_some()
            || actual.fragment().is_some()
            || !actual.username().is_empty()
            || actual.password().is_some()
        {
            return false;
        }
        // Owner/repository names are case-insensitive; API base prefixes are not.
        let e: Vec<_> = expected.path_segments().into_iter().flatten().collect();
        let a: Vec<_> = actual.path_segments().into_iter().flatten().collect();
        if e.len() != a.len() {
            return false;
        }
        let owner = e.len().saturating_sub(tail.len() + 2);
        e.iter().zip(a).enumerate().all(|(i, (e, a))| {
            if i == owner || i == owner + 1 {
                e.eq_ignore_ascii_case(a)
            } else {
                *e == a
            }
        })
    }
    fn record(
        &self,
        ctx: &TrackerContext<'_>,
        data: serde_json::Value,
    ) -> NativeResult<IssueRecord> {
        if data.get("pull_request").is_some() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "a GitHub pull request is not an ADM issue target",
            ));
        }
        let body_missing = data.get("body").is_none();
        let row: NativeIssue = serde_json::from_value(data).map_err(|_| invalid(ctx))?;
        if row.id == 0
            || row.number == 0
            || !matches!(row.state.as_str(), "open" | "closed")
            || !self.url_matches(ctx, &row.repository_url, &[])
            || !self.url_matches(ctx, &row.url, &["issues", &row.number.to_string()])
        {
            return Err(invalid(ctx));
        }
        let mut provider_data = BTreeMap::new();
        if body_missing {
            provider_data.insert("description_unavailable".into(), true.into());
        }
        if row.assignees.is_none() {
            provider_data.insert("assignees_unavailable".into(), true.into());
        }
        if let Some(status) = row.status {
            if status.id == 0 || status.name.trim().is_empty() || status.category.trim().is_empty()
            {
                return Err(invalid(ctx));
            }
            provider_data.insert(
                "planning_status".into(),
                serde_json::to_value(status).map_err(|_| invalid(ctx))?,
            );
        }
        if let Some(reason) = row.state_reason {
            provider_data.insert("state_reason".into(), reason.into());
        }
        if let Some(locked) = row.locked {
            provider_data.insert("locked".into(), locked.into());
        }
        if let Some(url) = row.html_url {
            provider_data.insert("html_url".into(), url.into());
        }
        Ok(IssueRecord {
            reference: IssueRef {
                connection: ctx.prepared.request.connection.clone(),
                provider: Provider::Github,
                scope: ctx.connection.scope().map_err(|_| invalid(ctx))?,
                native: NativeIssueId::Number {
                    number: row.number,
                    api_id: Some(row.id.to_string()),
                },
            },
            title: row.title,
            description: row.body,
            status: NativeStatus {
                id: None,
                name: Some(row.state),
            },
            labels: row
                .labels
                .into_iter()
                .map(|l| l.entry(ctx))
                .collect::<NativeResult<_>>()?,
            assignees: row
                .assignees
                .unwrap_or_default()
                .into_iter()
                .map(|u| u.entry(ctx))
                .collect::<NativeResult<_>>()?,
            provider_data,
        })
    }
    async fn get(&self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<IssueRecord> {
        let n = number(ctx, issue)?;
        let reply = self
            .read(ctx, self.target(ctx, &["issues", &n.to_string()], &[])?)
            .await?;
        let record = self.record(ctx, reply.data)?;
        if let NativeIssueId::Number { number, api_id } = &record.reference.native
            && (*number != n
                || matches!(&issue.native,NativeIssueId::Number {api_id:Some(expected),..} if Some(expected)!=api_id.as_ref()))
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
        if query.parent.is_some() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub parent-scoped query composition is not implemented",
            ));
        }
        let page = page_number(ctx, &query.page, None)?;
        let status = filter_status(ctx, &query.statuses)?;
        if query.assignees.len() > 1 {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub assignee filtering accepts one native login",
            ));
        }
        for label in &query.labels {
            if label.contains(',') {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "a comma-containing label cannot be represented by GitHub's comma-delimited list filter",
                ));
            }
        }
        for login in &query.assignees {
            if !valid_login(login) || matches!(login.as_str(), "none" | "*") {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "GitHub query needs an unambiguous literal assignee login, not a native wildcard",
                ));
            }
        }
        let mut params = vec![
            ("per_page".into(), query.page.size.to_string()),
            ("page".into(), page.to_string()),
        ];
        let search = query.text.is_some();
        let target = if let Some(text) = &query.text {
            let (owner, repo) = repository(ctx)?;
            let mut q = format!("repo:{owner}/{repo} is:issue {}", quoted(text));
            if let Some(status) = status.as_deref().filter(|s| *s != "all") {
                q.push_str(&format!(" state:{status}"));
            }
            for label in &query.labels {
                q.push_str(&format!(" label:{}", quoted(label)));
            }
            for login in &query.assignees {
                q.push_str(&format!(" assignee:{login}"));
            }
            params.push(("q".into(), q));
            self.client
                .scope()
                .endpoint(&["search", "issues"], &params)
                .map_err(|_| invalid(ctx))?
        } else {
            if let Some(status) = status {
                params.push(("state".into(), status));
            }
            if !query.labels.is_empty() {
                params.push(("labels".into(), query.labels.join(",")));
            }
            if let Some(login) = query.assignees.first() {
                params.push(("assignee".into(), login.clone()));
            }
            self.target(ctx, &["issues"], &params)?
        };
        let reply = self.read(ctx, target.clone()).await?;
        let (rows, incomplete, total) = if search {
            let data: Search =
                serde_json::from_value(reply.data.clone()).map_err(|_| invalid(ctx))?;
            (data.items, data.incomplete_results, data.total_count)
        } else {
            (
                serde_json::from_value::<Vec<serde_json::Value>>(reply.data.clone())
                    .map_err(|_| invalid(ctx))?,
                false,
                0,
            )
        };
        if rows.len() > query.page.size as usize {
            return Err(invalid(ctx));
        }
        let mut items = Vec::new();
        for row in rows {
            if row.get("pull_request").is_none() {
                items.push(self.record(ctx, row)?);
            }
        }
        let mut continuation = link_page(ctx, self.client.scope(), &target, &reply.response, None)?;
        let completeness = if incomplete || search && total > 1000 {
            if u64::from(page) * u64::from(query.page.size) >= 1000 {
                continuation = None;
            }
            Completeness::Incomplete {
                reason: if incomplete {
                    "GitHub explicitly reported incomplete search results"
                } else {
                    "GitHub search exposes at most the first 1000 matching results"
                }
                .into(),
            }
        } else if continuation.is_some() {
            Completeness::More
        } else {
            Completeness::Complete
        };
        Ok(success(
            ctx,
            ResultData::Issues(Page {
                items,
                continuation,
                completeness,
            }),
        ))
    }
    async fn metadata(
        &self,
        ctx: &TrackerContext<'_>,
        categories: &[MetadataKind],
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        if page.continuation.is_some() && categories.len() != 1 {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "follow a GitHub metadata category cursor with that category alone",
            ));
        }
        let mut result = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            let entries = match category {
                MetadataKind::Statuses => window(
                    ctx,
                    ["open", "closed"]
                        .into_iter()
                        .map(|name| MetadataEntry {
                            id: name.into(),
                            name: name.into(),
                        })
                        .collect(),
                    page,
                    *category,
                )?,
                MetadataKind::Fields => window(
                    ctx,
                    [
                        "title",
                        "description",
                        "labels",
                        "assignees",
                        "state",
                        "state_reason",
                    ]
                    .into_iter()
                    .map(|name| MetadataEntry {
                        id: name.into(),
                        name: name.into(),
                    })
                    .collect(),
                    page,
                    *category,
                )?,
                MetadataKind::Relationships => window(
                    ctx,
                    ["dependencies/blocked_by", "sub_issues"]
                        .into_iter()
                        .map(|name| MetadataEntry {
                            id: name.into(),
                            name: name.into(),
                        })
                        .collect(),
                    page,
                    *category,
                )?,
                MetadataKind::Labels | MetadataKind::Assignees => {
                    let number = page_number(ctx, page, Some(*category))?;
                    let target = self.target(
                        ctx,
                        &[if *category == MetadataKind::Labels {
                            "labels"
                        } else {
                            "assignees"
                        }],
                        &[
                            ("per_page".into(), page.size.to_string()),
                            ("page".into(), number.to_string()),
                        ],
                    )?;
                    let reply = self.read(ctx, target.clone()).await?;
                    let items = if *category == MetadataKind::Labels {
                        let labels: Vec<Label> =
                            serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
                        labels
                            .into_iter()
                            .map(|l| l.entry(ctx))
                            .collect::<NativeResult<Vec<_>>>()?
                    } else {
                        let users: Vec<User> =
                            serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
                        users
                            .into_iter()
                            .map(|u| u.entry(ctx))
                            .collect::<NativeResult<Vec<_>>>()?
                    };
                    if items.len() > page.size as usize {
                        return Err(invalid(ctx));
                    }
                    let continuation = link_page(
                        ctx,
                        self.client.scope(),
                        &target,
                        &reply.response,
                        Some(*category),
                    )?;
                    Page {
                        items,
                        completeness: if continuation.is_some() {
                            Completeness::More
                        } else {
                            Completeness::Complete
                        },
                        continuation,
                    }
                }
            };
            result.categories.insert(*category, entries);
        }
        Ok(success(ctx, ResultData::Metadata(result)))
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        repository(ctx)?;
        match &ctx.prepared.request.action {
            IssueAction::Capabilities => Ok(success(ctx, ResultData::Capabilities(capabilities()))),
            IssueAction::Metadata { categories, page } => {
                self.metadata(ctx, categories, page).await
            }
            IssueAction::List { query } => self.list(ctx, query).await,
            IssueAction::Get { issue } => Ok(success(
                ctx,
                ResultData::Issue(Box::new(self.get(ctx, issue).await?)),
            )),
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
impl TrackerAdapter for GithubAdapter {
    // Read futures own the HTTP exchange; there is no retained native process scope.
    // This does not attest remote provider-side cancellation.
    fn cancel_read(&self, _epoch: String, _read: String) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn provider(&self) -> Provider {
        Provider::Github
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|e| e)) })
    }
}
fn repository<'a>(ctx: &'a TrackerContext<'_>) -> NativeResult<(&'a str, &'a str)> {
    if let TrackerConnection::Github { repository, .. } = ctx.connection {
        repository.split_once('/').ok_or_else(|| invalid(ctx))
    } else {
        Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "GitHub adapter requires its frozen GitHub connection",
        ))
    }
}
fn number(ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<u64> {
    issue
        .validate_connection(&ctx.prepared.request.connection)
        .map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "foreign GitHub issue reference",
            )
        })?;
    if issue.provider != Provider::Github
        || issue.scope != ctx.connection.scope().map_err(|_| invalid(ctx))?
    {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "GitHub reference leaves the configured repository",
        ));
    }
    if let NativeIssueId::Number { number, api_id } = &issue.native {
        if api_id
            .as_ref()
            .is_some_and(|id| !id.parse::<u64>().is_ok_and(|id| id > 0))
        {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "GitHub API IDs must be positive native integers, not issue numbers or node IDs",
            ));
        }
        Ok(*number)
    } else {
        Err(invalid(ctx))
    }
}
fn filter_status(
    ctx: &TrackerContext<'_>,
    statuses: &[NativeStatus],
) -> NativeResult<Option<String>> {
    let mut names = std::collections::BTreeSet::new();
    for status in statuses {
        if status.id.is_some() || !matches!(status.name.as_deref(), Some("open" | "closed")) {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub state filtering uses native open/closed names, not workflow or state IDs",
            ));
        }
        if !names.insert(status.name.clone().unwrap()) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "duplicate native GitHub state filter",
            ));
        }
    }
    Ok(if names.len() == 2 {
        Some("all".into())
    } else {
        names.into_iter().next()
    })
}
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
fn valid_login(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'[' || b == b']')
}
#[derive(Deserialize)]
struct NativeIssue {
    id: u64,
    number: u64,
    url: String,
    repository_url: String,
    title: String,
    state: String,
    body: Option<String>,
    labels: Vec<Label>,
    assignees: Option<Vec<User>>,
    status: Option<PlanningStatus>,
    state_reason: Option<String>,
    locked: Option<bool>,
    html_url: Option<String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Label {
    Name(String),
    Object { id: Option<u64>, name: String },
}
impl Label {
    fn entry(self, ctx: &TrackerContext<'_>) -> NativeResult<MetadataEntry> {
        let entry = match self {
            Self::Name(name) => MetadataEntry {
                id: name.clone(),
                name,
            },
            Self::Object { id, name } => {
                if id == Some(0) {
                    return Err(invalid(ctx));
                }
                MetadataEntry {
                    id: id.map_or_else(|| name.clone(), |id| id.to_string()),
                    name,
                }
            }
        };
        if entry.name.trim().is_empty() {
            return Err(invalid(ctx));
        }
        Ok(entry)
    }
}
#[derive(serde::Serialize, Deserialize)]
struct PlanningStatus {
    id: u64,
    name: String,
    category: String,
}
#[derive(Deserialize)]
struct User {
    id: u64,
    login: String,
}
impl User {
    fn entry(self, ctx: &TrackerContext<'_>) -> NativeResult<MetadataEntry> {
        if self.id == 0 || self.login.trim().is_empty() {
            return Err(invalid(ctx));
        }
        Ok(MetadataEntry {
            id: self.id.to_string(),
            name: self.login,
        })
    }
}
#[derive(Deserialize)]
struct Search {
    total_count: u64,
    incomplete_results: bool,
    items: Vec<serde_json::Value>,
}
fn support(implemented: bool) -> Support {
    Support {
        implemented,
        availability: if implemented {
            Availability::Unknown {
                reason:
                    "requires configured API version, endpoint features, and repository permissions"
                        .into(),
            }
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!(
            "GitHub REST {GITHUB_API_VERSION}; official schema commit {GITHUB_SOURCE}"
        ),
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
                    ("labels", true),
                    ("assignees", true),
                    ("status.name.open", true),
                    ("status.name.closed", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Update,
                vec![
                    ("title", true),
                    ("description", true),
                    ("labels.set", true),
                    ("labels.delta.add", true),
                    ("labels.delta.remove_single", true),
                    ("labels.delta.mixed", false),
                    ("assignees.set", true),
                    ("assignees.delta.add", true),
                    ("assignees.delta.remove", true),
                    ("assignees.delta.mixed", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Transition,
                vec![
                    ("status.name", true),
                    ("status.id", false),
                    ("planning_status", false),
                ],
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
        filters: [
            ("text", true),
            ("statuses", true),
            ("labels", true),
            ("assignees", true),
            ("parent", false),
        ]
        .into_iter()
        .map(|(name, yes)| (name.into(), support(yes)))
        .collect(),
        relationships: [
            RelationshipKind::BlockedBy,
            RelationshipKind::Related,
            RelationshipKind::ChildOf,
        ]
        .into_iter()
        .map(|kind| (kind, support(kind != RelationshipKind::Related)))
        .collect(),
    }
}
