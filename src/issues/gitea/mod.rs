//! Closed Gitea release-1.24 REST-v1 protocol, not next/Forgejo compatibility.
use super::{classification::RequestRole, http::*, integrations::*, rest::*, *};
use crate::runner::{issue_execution::IssueCallOutcome, ports::PortFuture};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};
mod comments;
mod mutations;
mod relations;
pub const GITEA_SOURCE: &str = "7ed1e8987eb5da50b3ad5e3e863903cce45565b6";
pub const GITEA_RELEASE: &str = "1.24.0";
pub struct GiteaAdapter {
    client: Arc<HttpClient>,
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
struct Label {
    id: u64,
    name: String,
}
impl Label {
    fn entry(self, ctx: &TrackerContext<'_>) -> NativeResult<MetadataEntry> {
        if self.id == 0 || self.name.trim().is_empty() {
            return Err(invalid(ctx));
        }
        Ok(MetadataEntry {
            id: self.id.to_string(),
            name: self.name,
        })
    }
}
#[derive(Deserialize)]
struct Repo {
    id: u64,
    name: String,
    owner: String,
    full_name: String,
}
#[derive(Deserialize)]
struct NativeIssue {
    id: u64,
    number: u64,
    url: String,
    title: String,
    body: String,
    state: String,
    labels: Vec<Label>,
    assignees: Option<Vec<User>>,
    repository: Repo,
    html_url: String,
    is_locked: bool,
}
fn repo<'a>(ctx: &'a TrackerContext<'_>) -> NativeResult<(&'a str, &'a str)> {
    if let TrackerConnection::Gitea { repository, .. } = ctx.connection {
        repository.split_once('/').ok_or_else(|| invalid(ctx))
    } else {
        Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "Gitea requires its frozen named Gitea repository connection",
        ))
    }
}
fn number(ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<u64> {
    issue
        .validate_connection(&ctx.prepared.request.connection)
        .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "foreign Gitea connection"))?;
    if issue.provider != Provider::Gitea
        || issue.scope != ctx.connection.scope().map_err(|_| invalid(ctx))?
    {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "Gitea reference leaves the frozen repository",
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
                "Gitea API IDs must be native positive integers, not repository indices",
            ));
        }
        Ok(*number)
    } else {
        Err(invalid(ctx))
    }
}
fn statuses(ctx: &TrackerContext<'_>, states: &[NativeStatus]) -> NativeResult<Option<String>> {
    let mut names = std::collections::BTreeSet::new();
    for state in states {
        if state.id.is_some() || !matches!(state.name.as_deref(), Some("open" | "closed")) {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "Gitea native state is open/closed, not workflow labels or status UUIDs",
            ));
        }
        if !names.insert(state.name.clone().unwrap()) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "duplicate Gitea state filter",
            ));
        }
    }
    Ok(if names.len() == 2 {
        Some("all".into())
    } else {
        names.into_iter().next()
    })
}
impl GiteaAdapter {
    pub fn new(client: Arc<HttpClient>) -> Self {
        Self { client }
    }
    fn target(
        &self,
        ctx: &TrackerContext<'_>,
        tail: &[&str],
        query: &[(String, String)],
    ) -> NativeResult<HttpTarget> {
        let (owner, repo) = repo(ctx)?;
        let mut path = vec!["repos", owner, repo];
        path.extend_from_slice(tail);
        self.client.scope().endpoint(&path, query).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid Gitea scoped endpoint",
            )
        })
    }
    async fn read(&self, ctx: &TrackerContext<'_>, target: HttpTarget) -> NativeResult<JsonReply> {
        exchange(
            ctx,
            &self.client,
            HttpRequest::new(HttpMethod::Get, target),
            RequestRole::Read,
        )
        .await
    }
    async fn version(&self, ctx: &TrackerContext<'_>) -> NativeResult<()> {
        let target = self
            .client
            .scope()
            .endpoint(&["version"], &[])
            .map_err(|_| invalid(ctx))?;
        let reply = self.read(ctx, target).await?;
        let version = reply
            .data
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid(ctx))?;
        let parts: Vec<_> = version.split('.').collect();
        if parts.len() != 3
            || parts[0] != "1"
            || parts[1] != "24"
            || parts[2].parse::<u32>().is_err()
        {
            return Err(reject(
                ctx,
                ErrorKind::UnsupportedVersion,
                "Gitea adapter admits the release-1.24 API line only; newer next/Forgejo compatibility is not inferred",
            ));
        }
        Ok(())
    }
    fn record(&self, ctx: &TrackerContext<'_>, value: Value) -> NativeResult<IssueRecord> {
        if value.get("pull_request").is_none() || value.get("assignees").is_none() {
            return Err(invalid(ctx));
        }
        if value.get("pull_request").is_some_and(|v| !v.is_null()) {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "a Gitea pull request is not an ADM issue target",
            ));
        }
        let row: NativeIssue = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        let (owner, name) = repo(ctx)?;
        if row.id == 0
            || row.number == 0
            || row.repository.id == 0
            || !row.repository.owner.eq_ignore_ascii_case(owner)
            || !row.repository.name.eq_ignore_ascii_case(name)
            || !row
                .repository
                .full_name
                .eq_ignore_ascii_case(&format!("{owner}/{name}"))
            || !matches!(row.state.as_str(), "open" | "closed")
        {
            return Err(invalid(ctx));
        }
        let expected = self.target(ctx, &["issues", &row.number.to_string()], &[])?;
        let actual = url::Url::parse(&row.url).map_err(|_| invalid(ctx))?;
        let expected = url::Url::parse(expected.as_str()).map_err(|_| invalid(ctx))?;
        let expected_parts: Vec<_> = expected.path_segments().into_iter().flatten().collect();
        let actual_parts: Vec<_> = actual.path_segments().into_iter().flatten().collect();
        let owner = expected_parts.len().saturating_sub(4);
        let same_path = expected_parts.len() == actual_parts.len()
            && expected_parts
                .iter()
                .zip(actual_parts)
                .enumerate()
                .all(|(i, (a, b))| {
                    if i == owner || i == owner + 1 {
                        a.eq_ignore_ascii_case(b)
                    } else {
                        *a == b
                    }
                });
        if actual.origin() != expected.origin()
            || actual.query().is_some()
            || actual.fragment().is_some()
            || !actual.username().is_empty()
            || actual.password().is_some()
            || !same_path
        {
            return Err(invalid(ctx));
        }
        Ok(IssueRecord {
            reference: IssueRef {
                connection: ctx.prepared.request.connection.clone(),
                provider: Provider::Gitea,
                scope: ctx.connection.scope().map_err(|_| invalid(ctx))?,
                native: NativeIssueId::Number {
                    number: row.number,
                    api_id: Some(row.id.to_string()),
                },
            },
            title: row.title,
            description: Some(row.body),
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
            provider_data: BTreeMap::from([
                ("repository_id".into(), row.repository.id.into()),
                ("html_url".into(), row.html_url.into()),
                ("is_locked".into(), row.is_locked.into()),
            ]),
        })
    }
    async fn get(&self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<IssueRecord> {
        let n = number(ctx, issue)?;
        let reply = self
            .read(ctx, self.target(ctx, &["issues", &n.to_string()], &[])?)
            .await?;
        let record = self.record(ctx, reply.data)?;
        if !matches!(&record.reference.native,NativeIssueId::Number {number,api_id} if *number==n&&!matches!(&issue.native,NativeIssueId::Number {api_id:Some(expected),..} if Some(expected)!=api_id.as_ref()))
        {
            return Err(invalid(ctx));
        }
        Ok(record)
    }
    fn page(
        &self,
        ctx: &TrackerContext<'_>,
        reply: JsonReply,
        target: &HttpTarget,
        request: &PageRequest,
        category: Option<MetadataKind>,
    ) -> NativeResult<Page<Value>> {
        let items: Vec<Value> = serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
        if items.len() > request.size as usize {
            return Err(invalid(ctx));
        }
        let continuation = link_page(ctx, self.client.scope(), target, &reply.response, category)?;
        let totals: Vec<_> = reply
            .response
            .headers()
            .filter(|(k, _)| k.eq_ignore_ascii_case("x-total-count"))
            .map(|(_, v)| v)
            .collect();
        if totals.len() > 1 {
            return Err(invalid(ctx));
        }
        let total = totals
            .first()
            .map(|s| s.parse::<u64>().map_err(|_| invalid(ctx)))
            .transpose()?;
        let consumed = u64::from(page_number(ctx, request, category)?) * u64::from(request.size);
        let completeness = if continuation.is_some() {
            Completeness::More
        } else if total.is_some_and(|total| total <= consumed) {
            Completeness::Complete
        } else {
            Completeness::Incomplete {reason:"Gitea native next-link/count does not establish exhaustion; no next page was invented".into()}
        };
        Ok(Page {
            items,
            continuation,
            completeness,
        })
    }
    async fn label_filter(&self, ctx: &TrackerContext<'_>, name: &str) -> NativeResult<()> {
        let target = self.target(
            ctx,
            &["labels"],
            &[("limit".into(), "100".into()), ("page".into(), "1".into())],
        )?;
        let reply = self.read(ctx, target.clone()).await?;
        let request = PageRequest::default();
        let page = self.page(ctx, reply, &target, &request, None)?;
        let mut found = 0;
        for row in page.items {
            let label: Label = serde_json::from_value(row).map_err(|_| invalid(ctx))?;
            if label.name == name {
                label.entry(ctx)?;
                found += 1;
            }
        }
        if found != 1 {
            return Err(reject(
                ctx,
                if found > 1 {
                    ErrorKind::Conflict
                } else {
                    ErrorKind::Unsupported
                },
                "Gitea silently drops nonexistent label filters; this bounded native roster did not prove one exact literal label, and no broader issue query was sent",
            ));
        }
        Ok(())
    }
    async fn list(
        &self,
        ctx: &TrackerContext<'_>,
        query: &IssueQuery,
    ) -> NativeResult<IssueCallOutcome> {
        let p = page_number(ctx, &query.page, None)?;
        let state = statuses(ctx, &query.statuses)?;
        if query.parent.is_some()
            || query.labels.len() > 1
            || query.labels.iter().any(|l| l.contains(','))
            || query.assignees.len() > 1
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "Gitea 1.24 supports no admitted parent query or ambiguous multi-label/multi-assignee filter; its published label OR wording differs from the repository implementation",
            ));
        }
        if query.text.as_ref().is_some_and(|text| text.contains('\0')) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "Gitea would discard a NUL-containing search term",
            ));
        }
        if let Some(name) = query.labels.first() {
            self.label_filter(ctx, name).await?;
        }
        let mut params = vec![
            ("type".into(), "issues".into()),
            ("limit".into(), query.page.size.to_string()),
            ("page".into(), p.to_string()),
        ];
        if let Some(state) = state {
            params.push(("state".into(), state));
        }
        if let Some(text) = &query.text {
            params.push(("q".into(), text.clone()));
        }
        if let Some(label) = query.labels.first() {
            params.push(("labels".into(), label.clone()));
        }
        if let Some(user) = query.assignees.first() {
            params.push(("assigned_by".into(), user.clone()));
        }
        let target = self.target(ctx, &["issues"], &params)?;
        let reply = self.read(ctx, target.clone()).await?;
        let page = self.page(ctx, reply, &target, &query.page, None)?;
        let mut items = Vec::new();
        for row in page.items {
            if row.get("pull_request").is_some_and(|v| !v.is_null()) {
                continue;
            }
            let record = self.record(ctx, row)?;
            if query
                .labels
                .first()
                .is_some_and(|name| !record.labels.iter().any(|l| l.name == *name))
            {
                return Err(reject(
                    ctx,
                    ErrorKind::Protocol,
                    "Gitea returned a broader label result; it was not silently filtered or accepted",
                ));
            }
            items.push(record);
        }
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
        if request.continuation.is_some() && categories.len() != 1 {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "follow a Gitea category cursor with that category alone",
            ));
        }
        let mut metadata = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            let page = match category {
                MetadataKind::Statuses => window(
                    ctx,
                    ["open", "closed"]
                        .into_iter()
                        .map(|name| MetadataEntry {
                            id: name.into(),
                            name: name.into(),
                        })
                        .collect(),
                    request,
                    *category,
                )?,
                MetadataKind::Fields => window(
                    ctx,
                    ["title", "body", "labels", "assignees", "state"]
                        .into_iter()
                        .map(|name| MetadataEntry {
                            id: name.into(),
                            name: name.into(),
                        })
                        .collect(),
                    request,
                    *category,
                )?,
                MetadataKind::Relationships => window(
                    ctx,
                    vec![MetadataEntry {
                        id: "dependencies".into(),
                        name: "dependencies (blocked by)".into(),
                    }],
                    request,
                    *category,
                )?,
                MetadataKind::Labels | MetadataKind::Assignees => {
                    let p = page_number(ctx, request, Some(*category))?;
                    let target = self.target(
                        ctx,
                        &[if *category == MetadataKind::Labels {
                            "labels"
                        } else {
                            "assignees"
                        }],
                        &[
                            ("limit".into(), request.size.to_string()),
                            ("page".into(), p.to_string()),
                        ],
                    )?;
                    let reply = self.read(ctx, target.clone()).await?;
                    let native = self.page(ctx, reply, &target, request, Some(*category))?;
                    let items = native
                        .items
                        .into_iter()
                        .map(|v| {
                            if *category == MetadataKind::Labels {
                                let label: Label =
                                    serde_json::from_value(v).map_err(|_| invalid(ctx))?;
                                label.entry(ctx)
                            } else {
                                let user: User =
                                    serde_json::from_value(v).map_err(|_| invalid(ctx))?;
                                user.entry(ctx)
                            }
                        })
                        .collect::<NativeResult<Vec<_>>>()?;
                    Page {
                        items,
                        continuation: native.continuation,
                        completeness: native.completeness,
                    }
                }
            };
            metadata.categories.insert(*category, page);
        }
        Ok(success(ctx, ResultData::Metadata(metadata)))
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        repo(ctx)?;
        if matches!(ctx.prepared.request.action, IssueAction::Capabilities) {
            return Ok(success(ctx, ResultData::Capabilities(capabilities())));
        }
        self.version(ctx).await?;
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
impl TrackerAdapter for GiteaAdapter {
    // Read futures own the HTTP exchange; no retained native process scope.
    fn cancel_read(&self, _epoch: String, _read: String) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn provider(&self) -> Provider {
        Provider::Gitea
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|e| e)) })
    }
}
fn support(yes: bool) -> Support {
    Support {
        implemented: yes,
        availability: if yes {
            Availability::Unknown {
                reason:
                    "requires admitted Gitea release-1.24 host/repository features and permissions"
                        .into(),
            }
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!(
            "Gitea release {GITEA_RELEASE}, immutable {GITEA_SOURCE}; not next/Forgejo"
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
                    ("status.name", true),
                    ("labels.native_ids", true),
                    ("assignees.logins", true),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Update,
                vec![
                    ("title", true),
                    ("description", true),
                    ("assignees.set", true),
                    ("assignees.delta", false),
                    ("labels.set.dedicated", true),
                    ("labels.delta.add", true),
                    ("labels.delta.remove_single", true),
                    ("labels.delta.mixed", false),
                    ("labels.combined_edit", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Transition,
                vec![("status.name", true), ("status.id", false)],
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
            ("labels.single", true),
            ("labels.multiple", false),
            ("assignees.single", true),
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
        .map(|kind| (kind, support(kind == RelationshipKind::BlockedBy)))
        .collect(),
    }
}
