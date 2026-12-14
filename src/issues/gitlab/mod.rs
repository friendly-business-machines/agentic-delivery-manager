//! Explicit project-scoped GitLab REST v4. No CLI, Git, login, or host fallback.
use super::{classification::RequestRole, http::*, integrations::*, rest::*, *};
use crate::runner::{issue_execution::IssueCallOutcome, ports::PortFuture};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};
mod comments;
mod mutations;
mod relations;
pub const GITLAB_SOURCE: &str = "c72a4cd9f844e0a2805d57ac53faa8fca24cc3ab";
pub struct GitlabAdapter {
    client: Arc<HttpClient>,
}
#[derive(Deserialize)]
struct Project {
    id: u64,
    path_with_namespace: String,
}
#[derive(Deserialize)]
struct User {
    id: u64,
    username: String,
}
impl User {
    fn entry(self, ctx: &TrackerContext<'_>) -> NativeResult<MetadataEntry> {
        if self.id == 0 || self.username.trim().is_empty() {
            return Err(invalid(ctx));
        }
        Ok(MetadataEntry {
            id: self.id.to_string(),
            name: self.username,
        })
    }
}
#[derive(Deserialize)]
struct NativeIssue {
    id: u64,
    iid: u64,
    project_id: u64,
    title: String,
    description: Option<String>,
    state: String,
    labels: Vec<String>,
    assignees: Vec<User>,
    issue_type: Option<String>,
    web_url: Option<String>,
    confidential: Option<bool>,
}
fn project_selector<'a>(ctx: &'a TrackerContext<'_>) -> NativeResult<&'a str> {
    if let TrackerConnection::Gitlab { project, .. } = ctx.connection {
        Ok(project)
    } else {
        Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "GitLab adapter requires its frozen GitLab project connection",
        ))
    }
}
fn number(ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<u64> {
    issue
        .validate_connection(&ctx.prepared.request.connection)
        .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "foreign GitLab connection"))?;
    if issue.provider != Provider::Gitlab
        || issue.scope != ctx.connection.scope().map_err(|_| invalid(ctx))?
    {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "GitLab issue leaves the frozen project",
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
                "GitLab global API IDs must be positive native integers",
            ));
        }
        Ok(*number)
    } else {
        Err(invalid(ctx))
    }
}
// Notes and issue descriptions both enter GitLab's native quick-action interpreter.
// Check the extractor's CR-stripped text conservatively, including fenced lines;
// never escape/rewrite caller content or let it authorize undeclared field changes.
fn validate_literal_text(ctx: &TrackerContext<'_>, text: &str) -> NativeResult<()> {
    if text
        .replace('\r', "")
        .lines()
        .any(|line| line.trim_start().starts_with('/'))
    {
        return Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "GitLab slash-command lines can execute quick actions or rewrite supplied text; literal data is not silently escaped or executed",
        ));
    }
    Ok(())
}
impl GitlabAdapter {
    pub fn new(client: Arc<HttpClient>) -> Self {
        Self { client }
    }
    fn target(
        &self,
        ctx: &TrackerContext<'_>,
        project: &str,
        tail: &[&str],
        query: &[(String, String)],
    ) -> NativeResult<HttpTarget> {
        let mut path = vec!["projects", project];
        path.extend_from_slice(tail);
        self.client.scope().endpoint(&path, query).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid scoped GitLab REST endpoint",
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
    async fn project(&self, ctx: &TrackerContext<'_>) -> NativeResult<Project> {
        let selector = project_selector(ctx)?;
        let reply = self
            .read(ctx, self.target(ctx, selector, &[], &[])?)
            .await?;
        let project: Project = serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
        if project.id == 0
            || project.path_with_namespace.trim().is_empty()
            || if let Ok(id) = selector.parse::<u64>() {
                id != project.id
            } else {
                selector != project.path_with_namespace
            }
        {
            return Err(invalid(ctx));
        }
        Ok(project)
    }
    fn record(
        &self,
        ctx: &TrackerContext<'_>,
        project: &Project,
        value: Value,
    ) -> NativeResult<IssueRecord> {
        if value.get("description").is_none() {
            return Err(invalid(ctx));
        }
        let row: NativeIssue = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        if row.id == 0
            || row.iid == 0
            || row.project_id != project.id
            || !matches!(row.state.as_str(), "opened" | "closed")
        {
            return Err(invalid(ctx));
        }
        if row.issue_type.as_ref().is_some_and(|kind| kind != "issue") {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab incidents/tasks/work-item types are not silently exposed as ordinary issues",
            ));
        }
        let mut provider_data = BTreeMap::from([
            ("native_project_id".into(), row.project_id.into()),
            (
                "native_project_path".into(),
                project.path_with_namespace.clone().into(),
            ),
        ]);
        if let Some(kind) = row.issue_type {
            provider_data.insert("issue_type".into(), kind.into());
        }
        if let Some(url) = row.web_url {
            provider_data.insert("web_url".into(), url.into());
        }
        if let Some(confidential) = row.confidential {
            provider_data.insert("confidential".into(), confidential.into());
        }
        let labels = row
            .labels
            .into_iter()
            .map(|name| {
                if name.trim().is_empty() {
                    return Err(invalid(ctx));
                }
                Ok(MetadataEntry {
                    id: name.clone(),
                    name,
                })
            })
            .collect::<NativeResult<Vec<_>>>()?;
        let assignees = row
            .assignees
            .into_iter()
            .map(|u| u.entry(ctx))
            .collect::<NativeResult<Vec<_>>>()?;
        Ok(IssueRecord {
            reference: IssueRef {
                connection: ctx.prepared.request.connection.clone(),
                provider: Provider::Gitlab,
                scope: ctx.connection.scope().map_err(|_| invalid(ctx))?,
                native: NativeIssueId::Number {
                    number: row.iid,
                    api_id: Some(row.id.to_string()),
                },
            },
            title: row.title,
            description: row.description,
            status: NativeStatus {
                id: None,
                name: Some(row.state),
            },
            labels,
            assignees,
            provider_data,
        })
    }
    async fn get_in(
        &self,
        ctx: &TrackerContext<'_>,
        project: &Project,
        issue: &IssueRef,
    ) -> NativeResult<IssueRecord> {
        let iid = number(ctx, issue)?;
        let reply = self
            .read(
                ctx,
                self.target(
                    ctx,
                    &project.id.to_string(),
                    &["issues", &iid.to_string()],
                    &[],
                )?,
            )
            .await?;
        let record = self.record(ctx, project, reply.data)?;
        if !matches!(&record.reference.native,NativeIssueId::Number {number:n,api_id} if *n==iid&& !matches!(&issue.native,NativeIssueId::Number {api_id:Some(expected),..} if Some(expected)!=api_id.as_ref()))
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
        let linked = link_page(ctx, self.client.scope(), target, &reply.response, category)?;
        let values: Vec<_> = reply
            .response
            .headers()
            .filter(|(name, _)| name.eq_ignore_ascii_case("x-next-page"))
            .map(|(_, value)| value)
            .collect();
        if values.len() > 1 {
            return Err(invalid(ctx));
        }
        let mut next = linked;
        let completeness = if let Some(value) = values.first() {
            if value.trim().is_empty() {
                if next.is_some() {
                    return Err(invalid(ctx));
                }
                Completeness::Complete
            } else {
                let n = value.parse::<u32>().map_err(|_| invalid(ctx))?;
                if page_number(ctx, request, category)?.checked_add(1) != Some(n) {
                    return Err(invalid(ctx));
                }
                let header = continuation(ctx, n, category)?;
                if next.as_ref().is_some_and(|native| native != &header) {
                    return Err(invalid(ctx));
                }
                next = Some(header);
                Completeness::More
            }
        } else if next.is_some() {
            Completeness::More
        } else {
            Completeness::Incomplete {reason:"GitLab omitted native continuation metadata; no exhaustion or invented next page was inferred".into()}
        };
        Ok(Page {
            items,
            continuation: next,
            completeness,
        })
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
                "GitLab REST issue parent filtering is not approximated with epic or work-item hierarchy",
            ));
        }
        let p = page_number(ctx, &query.page, None)?;
        let state = state_filter(ctx, &query.statuses)?;
        if query.labels.iter().any(|l| {
            l.contains(',') || l.eq_ignore_ascii_case("none") || l.eq_ignore_ascii_case("any")
        }) {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab comma-delimited/special-value label filters cannot represent these literal names",
            ));
        }
        if query.assignees.len() > 1
            || query
                .assignees
                .iter()
                .any(|id| !id.parse::<u64>().is_ok_and(|id| id > 0))
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab assignee filtering uses one positive native user ID, not usernames or wildcards",
            ));
        }
        let project = self.project(ctx).await?;
        let mut params = vec![
            ("scope".into(), "all".into()),
            ("issue_type".into(), "issue".into()),
            ("per_page".into(), query.page.size.to_string()),
            ("page".into(), p.to_string()),
        ];
        if let Some(state) = state {
            params.push(("state".into(), state));
        }
        if !query.labels.is_empty() {
            params.push(("labels".into(), query.labels.join(",")));
        }
        if let Some(id) = query.assignees.first() {
            params.push(("assignee_id".into(), id.clone()));
        }
        if let Some(text) = &query.text {
            params.push(("search".into(), text.clone()));
            params.push(("in".into(), "title,description".into()));
        }
        let target = self.target(ctx, &project.id.to_string(), &["issues"], &params)?;
        let reply = self.read(ctx, target.clone()).await?;
        let page = self.page(ctx, reply, &target, &query.page, None)?;
        let items = page
            .items
            .into_iter()
            .map(|v| self.record(ctx, &project, v))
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
        if request.continuation.is_some() && categories.len() != 1 {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "follow a GitLab metadata category cursor with that category alone",
            ));
        }
        for category in categories {
            page_number(ctx, request, Some(*category))?;
        }
        let project = self.project(ctx).await?;
        let mut result = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            let page = match category {
                MetadataKind::Statuses => window(
                    ctx,
                    ["opened", "closed"]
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
                    [
                        "title",
                        "description",
                        "labels",
                        "assignee_ids",
                        "state_event",
                    ]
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
                    ["relates_to", "blocks", "is_blocked_by"]
                        .into_iter()
                        .map(|name| MetadataEntry {
                            id: name.into(),
                            name: name.into(),
                        })
                        .collect(),
                    request,
                    *category,
                )?,
                MetadataKind::Labels | MetadataKind::Assignees => {
                    let p = page_number(ctx, request, Some(*category))?;
                    let target = self.target(
                        ctx,
                        &project.id.to_string(),
                        &[if *category == MetadataKind::Labels {
                            "labels"
                        } else {
                            "users"
                        }],
                        &[
                            ("per_page".into(), request.size.to_string()),
                            ("page".into(), p.to_string()),
                        ],
                    )?;
                    let reply = self.read(ctx, target.clone()).await?;
                    let page = self.page(ctx, reply, &target, request, Some(*category))?;
                    let items = page
                        .items
                        .into_iter()
                        .map(|v| {
                            if *category == MetadataKind::Labels {
                                #[derive(Deserialize)]
                                struct Label {
                                    id: u64,
                                    name: String,
                                }
                                let label: Label =
                                    serde_json::from_value(v).map_err(|_| invalid(ctx))?;
                                if label.id == 0 || label.name.trim().is_empty() {
                                    return Err(invalid(ctx));
                                }
                                Ok(MetadataEntry {
                                    id: label.id.to_string(),
                                    name: label.name,
                                })
                            } else {
                                let user: User =
                                    serde_json::from_value(v).map_err(|_| invalid(ctx))?;
                                user.entry(ctx)
                            }
                        })
                        .collect::<NativeResult<Vec<_>>>()?;
                    Page {
                        items,
                        continuation: page.continuation,
                        completeness: page.completeness,
                    }
                }
            };
            result.categories.insert(*category, page);
        }
        Ok(success(ctx, ResultData::Metadata(result)))
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        project_selector(ctx)?;
        match &ctx.prepared.request.action {
            IssueAction::Capabilities => Ok(success(ctx, ResultData::Capabilities(capabilities()))),
            IssueAction::Metadata { categories, page } => {
                self.metadata(ctx, categories, page).await
            }
            IssueAction::List { query } => self.list(ctx, query).await,
            IssueAction::Get { issue } => {
                number(ctx, issue)?;
                let project = self.project(ctx).await?;
                Ok(success(
                    ctx,
                    ResultData::Issue(Box::new(self.get_in(ctx, &project, issue).await?)),
                ))
            }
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
fn state_filter(ctx: &TrackerContext<'_>, states: &[NativeStatus]) -> NativeResult<Option<String>> {
    let mut values = std::collections::BTreeSet::new();
    for state in states {
        if state.id.is_some() || !matches!(state.name.as_deref(), Some("opened" | "closed")) {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab REST state uses opened/closed, not GitHub open or label-based workflow state",
            ));
        }
        if !values.insert(state.name.clone().unwrap()) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "duplicate native GitLab state filter",
            ));
        }
    }
    Ok(if values.len() == 2 {
        Some("all".into())
    } else {
        values.into_iter().next()
    })
}
impl TrackerAdapter for GitlabAdapter {
    // Read futures own the HTTP exchange; no retained native process scope.
    fn cancel_read(&self, _epoch: String, _read: String) -> PortFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn provider(&self) -> Provider {
        Provider::Gitlab
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|e| e)) })
    }
}
fn support(yes: bool) -> Support {
    Support {
        implemented: yes,
        availability: if yes {
            Availability::Unknown {reason:"configured REST-v4 host/project, edition, and permissions are not live verified".into()}
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!("official GitLab REST-v4 docs at {GITLAB_SOURCE}"),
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
                    ("status.name.opened", true),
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
                    ("labels.delta", true),
                    ("assignees.set", true),
                    ("assignees.delta", false),
                    ("provider_fields", false),
                ],
            ),
            (
                Operation::Transition,
                vec![
                    ("status.name", true),
                    ("status.id", false),
                    ("label_workflow_state", false),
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
        .map(|kind| (kind, support(kind != RelationshipKind::ChildOf)))
        .collect(),
    }
}
