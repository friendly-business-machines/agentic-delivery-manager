//! Backlog.md v1.57.4 native adapter. Source protocol provenance is checked in;
//! no installed CLI, process manager, configuration migration, or setup fallback.
mod comments;
mod config;
mod mutations;
mod pages;
use super::{classification::*, integrations::*, process::*, *};
use crate::runner::{
    issue_execution::IssueCallOutcome,
    issue_records::{PreparedIssueRequest, issue_digest},
    ports::PortFuture,
};
use config::Configuration;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Arc};
type NativeResult<T> = std::result::Result<T, IssueCallOutcome>;
pub const BACKLOG_VERSION: &str = "1.57.4";
pub const BACKLOG_SOURCE: &str = "3f6349bae5c26abdf5ac528c3a9fdde723a9ab6c";
pub struct BacklogMdAdapter {
    port: Arc<NativeProcessPort>,
}
impl BacklogMdAdapter {
    pub fn new(port: Arc<NativeProcessPort>) -> Result<Self, String> {
        if port.connection().provider() != Provider::BacklogMd {
            return Err("Backlog.md adapter requires a Backlog.md native port".into());
        }
        Ok(Self { port })
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        let config = self.configuration(ctx).await?;
        let version = ctx
            .process(
                &self.port,
                NativeArgs::new().flag("--version").unwrap(),
                RequestRole::Read,
            )
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        version
            .output
            .require_version(BACKLOG_VERSION)
            .map_err(|error| process_error(ctx, RequestRole::Read, error))?;
        match &ctx.prepared.request.action {
            IssueAction::Capabilities => Ok(success(ctx, ResultData::Capabilities(capabilities()))),
            IssueAction::Metadata { categories, page } => {
                self.metadata(ctx, &config, categories, page)
            }
            IssueAction::List { query } => self.list(ctx, &config, query).await,
            IssueAction::Get { issue } => {
                let task = self.get(ctx, &config, issue).await?;
                Ok(success(
                    ctx,
                    ResultData::Issue(Box::new(task.record(ctx, &config, true)?)),
                ))
            }
            IssueAction::Create { fields } => self.create(ctx, &config, fields).await,
            IssueAction::Update { issue, patch } => self.update(ctx, &config, issue, patch).await,
            IssueAction::Transition { issue, status } => {
                self.transition(ctx, &config, issue, status).await
            }
            IssueAction::CommentsList {issue,page}=>self.comments_list(ctx,&config,issue,page).await,
            IssueAction::CommentAdd {issue,body}=>self.comment_add(ctx,&config,issue,body).await,
            IssueAction::RelationsList {issue,page}=>self.relations_list(ctx,&config,issue,page).await,
            IssueAction::RelationAdd {..}|IssueAction::RelationRemove {..}=>Err(failure(ctx.prepared.request.action.operation(),ErrorKind::Unsupported,None,"Backlog.md v1.57.4 only replaces the whole dependency list; no native incremental relationship add/remove or parent/link edit is implemented, and no emulation was attempted".into(),false,&ctx.redactor())),
        }
    }
    async fn json(
        &self,
        ctx: &TrackerContext<'_>,
        args: NativeArgs,
    ) -> NativeResult<serde_json::Value> {
        let reply = ctx
            .process(&self.port, args, RequestRole::Read)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        if reply.output.exit != 0 {
            if ctx.budget.prior_mutation() {
                return Err(uncertain(
                    "Backlog.md verification failed after a mutation; effect unresolved",
                    &ctx.redactor(),
                ));
            }
            if reply.output.stdout().is_empty()
                && let Some(IssueRef {native:NativeIssueId::Local {id},..})=ctx.prepared.request.action.target()
                && std::str::from_utf8(reply.output.stderr()).ok().map(str::trim)==Some(format!("Task {id} not found. Task lookups read only the local working copy; use 'backlog browser' to see tasks from other branches.").as_str())
            {return Err(failure(ctx.prepared.request.action.operation(),ErrorKind::NotFoundOrInaccessible,None,"Backlog.md task is missing or inaccessible in the local working copy; this is not global absence".into(),true,&ctx.redactor()))}
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::Protocol,
                None,
                "Backlog.md read command exited unsuccessfully; no empty result was inferred"
                    .into(),
                true,
                &ctx.redactor(),
            ));
        }
        let value: serde_json::Value = crate::run_store::decode(reply.output.stdout())
            .map_err(|_| invalid_response(reply.context, &ctx.redactor()))?;
        if value.get("schemaVersion").and_then(|v| v.as_u64()) != Some(1) {
            if ctx.budget.prior_mutation() {
                return Err(uncertain(
                    "Backlog.md verification envelope is unsupported after a mutation",
                    &ctx.redactor(),
                ));
            }
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::UnsupportedVersion,
                None,
                "unsupported Backlog.md JSON envelope version".into(),
                true,
                &ctx.redactor(),
            ));
        }
        Ok(value)
    }
    async fn get(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
    ) -> NativeResult<Task> {
        let id = local_id(ctx, config, issue)?;
        let args = NativeArgs::new()
            .word("task")
            .unwrap()
            .word("view")
            .unwrap()
            .positional(id)
            .map_err(|e| process_error(ctx, RequestRole::Read, e))?
            .flag("--json")
            .unwrap();
        let value = self.json(ctx, args).await?;
        if value.get("kind").and_then(|v| v.as_str()) != Some("task-view") {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        if value.get("task").is_none_or(|task| {
            ["description", "path", "parentTaskId"]
                .iter()
                .any(|key| task.get(*key).is_none())
        }) {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let task: Task = serde_json::from_value(
            value
                .get("task")
                .cloned()
                .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?,
        )
        .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
        if task.id != id {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        task.record(ctx, config, true)?;
        Ok(task)
    }
}
impl TrackerAdapter for BacklogMdAdapter {
    fn provider(&self) -> Provider {
        Provider::BacklogMd
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|outcome| outcome)) })
    }
    fn cancel_read(&self, epoch: String, read: String) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.port
                .cancel_read(&epoch, &read)
                .await
                .map_err(|_| "native read cancellation is unresolved".into())
        })
    }
    fn cancel(&self, prepared: PreparedIssueRequest) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.port
                .cancel_operation(
                    prepared.run.as_str(),
                    prepared.visit.as_str(),
                    prepared.operation.as_str(),
                )
                .await
                .map_err(|_| "native scope cancellation is unresolved".into())
        })
    }
}
fn read_context(ctx: &TrackerContext<'_>) -> ResponseContext {
    ResponseContext {
        operation: ctx.prepared.request.action.operation(),
        role: RequestRole::Read,
        prior_mutation: ctx.budget.prior_mutation(),
    }
}
fn process_error(
    ctx: &TrackerContext<'_>,
    role: RequestRole,
    error: ProcessError,
) -> IssueCallOutcome {
    ProviderFailure::Process {
        context: ResponseContext {
            role,
            ..read_context(ctx)
        },
        error,
    }
    .outcome(&ctx.redactor())
}
fn success(ctx: &TrackerContext<'_>, data: ResultData) -> IssueCallOutcome {
    let empty = match &data {
        ResultData::Issues(p) => p.items.is_empty(),
        ResultData::Comments(p) => p.items.is_empty(),
        ResultData::Relationships(p) => p.items.is_empty(),
        _ => false,
    };
    IssueCallOutcome::Confirmed {
        result: Box::new(IssueResult {
            schema_version: 1,
            operation: ctx.prepared.request.action.operation(),
            outcome: if empty {
                Outcome::Empty
            } else {
                Outcome::Succeeded
            },
            data,
            error: None,
        }),
        external_started: ctx.budget.requests() > 0,
    }
}
fn input(ctx: &TrackerContext<'_>, message: &str) -> IssueCallOutcome {
    failure(
        ctx.prepared.request.action.operation(),
        ErrorKind::InvalidInput,
        None,
        message.into(),
        false,
        &ctx.redactor(),
    )
}
fn local_id<'a>(
    ctx: &TrackerContext<'_>,
    _config: &Configuration,
    issue: &'a IssueRef,
) -> NativeResult<&'a str> {
    if issue.connection != ctx.prepared.request.connection
        || issue.provider != Provider::BacklogMd
        || !ctx
            .connection
            .scope()
            .is_ok_and(|scope| scope == issue.scope)
    {
        return Err(input(
            ctx,
            "Backlog.md reference does not match the frozen local project",
        ));
    }
    let NativeIssueId::Local { id } = &issue.native else {
        return Err(input(ctx, "Backlog.md requires a canonical native task ID"));
    };
    if !valid_id(id) {
        return Err(input(ctx, "invalid Backlog.md canonical task ID"));
    }
    Ok(id)
}
fn valid_id(id: &str) -> bool {
    native_identity(id).is_some()
}
fn native_identity(id: &str) -> Option<String> {
    let (prefix, body) = id.split_once('-')?;
    if prefix.is_empty()
        || !prefix.bytes().all(|b| b.is_ascii_alphabetic())
        || !body
            .split(['.', '_', '-'])
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return None;
    }
    let body = if body
        .split('.')
        .all(|part| part.bytes().all(|b| b.is_ascii_digit()))
    {
        body.split('.')
            .map(|part| {
                let s = part.trim_start_matches('0');
                if s.is_empty() { "0" } else { s }
            })
            .collect::<Vec<_>>()
            .join(".")
    } else {
        body.to_ascii_uppercase()
    };
    Some(format!("{}-{body}", prefix.to_ascii_uppercase()))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    title: String,
    status: String,
    archived: bool,
    labels: Vec<String>,
    assignees: Vec<String>,
    dependencies: Vec<String>,
    parent_task_id: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    comments: Option<Vec<comments::NativeComment>>,
}
impl Task {
    fn record(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        detail: bool,
    ) -> NativeResult<IssueRecord> {
        if !valid_id(&self.id)
            || self.title.trim().is_empty()
            || self.status.trim().is_empty()
            || self
                .labels
                .iter()
                .chain(&self.assignees)
                .any(|s| s.trim().is_empty())
            || self.dependencies.iter().any(|id| !valid_id(id))
            || self.parent_task_id.as_ref().is_some_and(|id| !valid_id(id))
        {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        if self.path.as_ref().is_some_and(|path| {
            !path.starts_with(&format!("{}/", config.directory))
                || validate_issue_path(path, false).is_err()
        }) {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let reference = IssueRef {
            connection: ctx.prepared.request.connection.clone(),
            provider: Provider::BacklogMd,
            scope: ctx
                .connection
                .scope()
                .map_err(|_| input(ctx, "invalid Backlog.md scope"))?,
            native: NativeIssueId::Local {
                id: self.id.clone(),
            },
        };
        let entry = |s: &String| MetadataEntry {
            id: s.clone(),
            name: s.clone(),
        };
        Ok(IssueRecord {
            reference,
            title: self.title.clone(),
            description: if detail {
                self.description.clone()
            } else {
                None
            },
            status: NativeStatus {
                id: None,
                name: Some(self.status.clone()),
            },
            labels: self.labels.iter().map(entry).collect(),
            assignees: self.assignees.iter().map(entry).collect(),
            provider_data: BTreeMap::from([
                ("archived".into(), self.archived.into()),
                ("description_available".into(), detail.into()),
                (
                    "direct_dependencies".into(),
                    serde_json::json!(self.dependencies),
                ),
                (
                    "parent_task_id".into(),
                    serde_json::json!(self.parent_task_id),
                ),
            ]),
        })
    }
}
fn support(implemented: bool) -> Support {
    Support {
        implemented,
        availability: if implemented {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!(
            "Backlog.md {BACKLOG_VERSION} source {BACKLOG_SOURCE}; version and safe config checked"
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
                    )),
                )
            })
            .collect(),
        fields: BTreeMap::from([
            (
                Operation::Create,
                ["title", "description", "status.name", "labels", "assignees"]
                    .into_iter()
                    .map(|s| (s.into(), support(true)))
                    .collect(),
            ),
            (
                Operation::Update,
                [
                    "title",
                    "description",
                    "labels.set",
                    "labels.add",
                    "labels.remove",
                    "assignees.set",
                ]
                .into_iter()
                .map(|s| (s.into(), support(true)))
                .chain([
                    ("assignees.add".into(), support(false)),
                    ("assignees.remove".into(), support(false)),
                ])
                .collect(),
            ),
            (
                Operation::Transition,
                BTreeMap::from([
                    ("status.name".into(), support(true)),
                    ("status.id".into(), support(false)),
                ]),
            ),
        ]),
        filters: ["text", "statuses", "labels", "assignees", "parent"]
            .into_iter()
            .map(|name| (name.into(), support(true)))
            .collect(),
        relationships: BTreeMap::from([
            (RelationshipKind::BlockedBy, support(true)),
            (RelationshipKind::ChildOf, support(true)),
            (RelationshipKind::Related, support(false)),
        ]),
    }
}
