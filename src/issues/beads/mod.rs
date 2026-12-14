//! Beads v1.4.0 native protocol. Topology support and mutation evidence fail closed.
mod comments;
mod config;
mod mutations;
mod reads;
use super::{classification::*, integrations::*, process::*, *};
use crate::runner::{
    issue_execution::IssueCallOutcome, issue_records::PreparedIssueRequest, ports::PortFuture,
};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Arc};
type NativeResult<T> = Result<T, IssueCallOutcome>;
pub const BEADS_VERSION: &str = "1.4.0";
pub const BEADS_SOURCE: &str = "98652e20e06d6e1f5d20c54533dd5640119f6bc2";
pub struct BeadsAdapter {
    port: Arc<NativeProcessPort>,
}
impl BeadsAdapter {
    pub fn new(port: Arc<NativeProcessPort>) -> Result<Self, String> {
        if port.connection().provider() != Provider::Beads {
            return Err("Beads adapter requires a Beads native port".into());
        }
        Ok(Self { port })
    }
    async fn execute(&self, ctx: &TrackerContext<'_>) -> NativeResult<IssueCallOutcome> {
        self.configuration(ctx).await?;
        if ctx.prepared.request.action.operation().is_mutation() {
            self.write_configuration(ctx).await?;
        }
        let version = self
            .json(ctx, NativeArgs::beads_v1().word("version").unwrap())
            .await?;
        if version.get("version").and_then(|v| v.as_str()) != Some(BEADS_VERSION) {
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::UnsupportedVersion,
                None,
                "Beads requires the pinned native v1.4.0 protocol".into(),
                true,
                &ctx.redactor(),
            ));
        }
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
    async fn json(
        &self,
        ctx: &TrackerContext<'_>,
        args: NativeArgs,
    ) -> NativeResult<serde_json::Value> {
        let args = args.flag("--json").unwrap().flag("--readonly").unwrap();
        let reply = ctx
            .process(&self.port, args, RequestRole::Read)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        if matches!(
            ctx.prepared.request.action.operation(),
            Operation::RelationsList | Operation::RelationAdd | Operation::RelationRemove
        ) && reply
            .output
            .stderr()
            .iter()
            .any(|b| !b.is_ascii_whitespace())
        {
            if ctx.budget.prior_mutation() {
                return Err(uncertain(
                    "Beads dependency follow-up has warnings after mutation",
                    &ctx.redactor(),
                ));
            }
            return Err(failure(ctx.prepared.request.action.operation(),ErrorKind::Protocol,None,"Beads dependency batch has warnings; completeness was not inferred from partial output".into(),true,&ctx.redactor()));
        }
        if reply.output.exit != 0 {
            if ctx.budget.prior_mutation() {
                return Err(uncertain(
                    "Beads follow-up failed after a mutation; effect remains unresolved",
                    &ctx.redactor(),
                ));
            }
            return Err(failure(ctx.prepared.request.action.operation(),ErrorKind::Transport,None,"Beads native read failed; inspect the supported existing store/service configuration; nothing was inferred empty".into(),true,&ctx.redactor()));
        }
        let value: serde_json::Value = crate::run_store::decode(reply.output.stdout())
            .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
        if value.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
            if ctx.budget.prior_mutation() {
                return Err(uncertain(
                    "Beads follow-up has no supported envelope after a mutation",
                    &ctx.redactor(),
                ));
            }
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::UnsupportedVersion,
                None,
                "unsupported Beads native JSON envelope".into(),
                true,
                &ctx.redactor(),
            ));
        }
        if value.get("error").is_some() {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        value
            .get("data")
            .cloned()
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))
    }
}
impl TrackerAdapter for BeadsAdapter {
    fn provider(&self) -> Provider {
        Provider::Beads
    }
    fn call<'a>(&'a self, ctx: TrackerContext<'a>) -> PortFuture<'a, IssueCallOutcome> {
        Box::pin(async move { Ok(self.execute(&ctx).await.unwrap_or_else(|e| e)) })
    }
    fn cancel_read(&self, epoch: String, read: String) -> PortFuture<'_, ()> {
        Box::pin(async move {
            self.port
                .cancel_read(&epoch, &read)
                .await
                .map_err(|_| "Beads read cancellation is unresolved".into())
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
                .map_err(|_| "Beads scope cancellation is unresolved".into())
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
fn process_error(ctx: &TrackerContext<'_>, error: ProcessError) -> IssueCallOutcome {
    ProviderFailure::Process {
        context: read_context(ctx),
        error,
    }
    .outcome(&ctx.redactor())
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
fn unsupported(ctx: &TrackerContext<'_>, message: &str) -> IssueCallOutcome {
    failure(
        ctx.prepared.request.action.operation(),
        ErrorKind::Unsupported,
        None,
        message.into(),
        false,
        &ctx.redactor(),
    )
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
fn support(implemented: bool) -> Support {
    Support {
        implemented,
        availability: if implemented {
            Availability::Unknown {reason:"native protocol implemented; permissions/store health are not an independent live verification".into()}
        } else {
            Availability::Unavailable {
                reason: "not supported by the pinned native adapter contract".into(),
            }
        },
        evidence: format!("Beads {BEADS_VERSION} source {BEADS_SOURCE}"),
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
            .map(|f| (f.into(), support(true)))
            .collect(),
        relationships: [
            RelationshipKind::BlockedBy,
            RelationshipKind::ChildOf,
            RelationshipKind::Related,
        ]
        .into_iter()
        .map(|kind| (kind, support(true)))
        .collect(),
    }
}
fn local_id<'a>(ctx: &TrackerContext<'_>, issue: &'a IssueRef) -> NativeResult<&'a str> {
    if issue.connection != ctx.prepared.request.connection
        || issue.provider != Provider::Beads
        || !ctx.connection.scope().is_ok_and(|s| s == issue.scope)
    {
        return Err(input(
            ctx,
            "Beads reference belongs to another local project",
        ));
    }
    let NativeIssueId::Local { id } = &issue.native else {
        return Err(input(ctx, "Beads requires an explicit native issue ID"));
    };
    if !valid_id(id) {
        return Err(input(ctx, "invalid Beads native issue ID"));
    }
    Ok(id)
}
fn valid_id(id: &str) -> bool {
    !id.starts_with('-')
        && id.contains('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
}
#[derive(Deserialize)]
struct NativeIssue {
    id: String,
    title: String,
    status: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    assignee: Option<String>,
    #[serde(default)]
    issue_type: Option<String>,
    #[serde(default)]
    priority: Option<u8>,
}
impl NativeIssue {
    fn record(self, ctx: &TrackerContext<'_>) -> NativeResult<IssueRecord> {
        if !valid_id(&self.id)
            || self.title.trim().is_empty()
            || self.status.trim().is_empty()
            || self.labels.iter().any(|s| s.trim().is_empty())
        {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let entry = |s: String| MetadataEntry {
            id: s.clone(),
            name: s,
        };
        let mut provider_data = BTreeMap::new();
        if let Some(kind) = self.issue_type {
            provider_data.insert("issue_type".into(), kind.into());
        }
        if let Some(priority) = self.priority {
            provider_data.insert("priority".into(), priority.into());
        }
        Ok(IssueRecord {
            reference: IssueRef {
                connection: ctx.prepared.request.connection.clone(),
                provider: Provider::Beads,
                scope: ctx
                    .connection
                    .scope()
                    .map_err(|_| input(ctx, "invalid Beads scope"))?,
                native: NativeIssueId::Local { id: self.id },
            },
            title: self.title,
            description: self.description,
            status: NativeStatus {
                id: None,
                name: Some(self.status),
            },
            labels: self.labels.into_iter().map(entry).collect(),
            assignees: self
                .assignee
                .filter(|s| !s.is_empty())
                .into_iter()
                .map(entry)
                .collect(),
            provider_data,
        })
    }
}
