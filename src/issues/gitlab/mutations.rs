use super::*;
use crate::issues::classification::{HttpDecision, classify_http, uncertain};
use serde_json::{Map, json};
fn labels(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<String> {
    if values.iter().any(|v| v.contains(',')) {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "literal comma-containing GitLab label names cannot be split into native CSV writes",
        ));
    }
    Ok(values.join(","))
}
fn users(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<Vec<u64>> {
    values
        .iter()
        .map(|v| {
            v.parse::<u64>().ok().filter(|id| *id > 0).ok_or_else(|| {
                reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "GitLab assignment uses native positive numeric user IDs, not names",
                )
            })
        })
        .collect()
}
fn state(ctx: &TrackerContext<'_>, status: &NativeStatus) -> NativeResult<String> {
    state_filter(ctx, std::slice::from_ref(status))?.ok_or_else(|| invalid(ctx))
}
fn confirms_labels(record: &IssueRecord, patch: &CollectionPatch) -> bool {
    let has = |name: &str| record.labels.iter().any(|l| l.name == name);
    match patch {
        CollectionPatch::Set { values } => {
            record.labels.len() == values.len() && values.iter().all(|v| has(v))
        }
        CollectionPatch::Delta { add, remove } => {
            add.iter().all(|v| has(v)) && remove.iter().all(|v| !has(v))
        }
    }
}
fn confirms_users(record: &IssueRecord, values: &[String]) -> bool {
    record.assignees.len() == values.len()
        && values
            .iter()
            .all(|id| record.assignees.iter().any(|u| u.id == *id))
}
impl GitlabAdapter {
    pub(super) async fn write(
        &self,
        ctx: &TrackerContext<'_>,
        method: HttpMethod,
        target: HttpTarget,
        body: &Value,
        status: u16,
    ) -> NativeResult<Value> {
        let request = HttpRequest::new(method, target);
        let request = if body.is_null() {
            request
        } else {
            request
                .json(body)
                .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "invalid GitLab JSON mutation"))?
        };
        let reply = ctx
            .http(&self.client, request, RequestRole::Mutation)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        // The documented issue update 409 can already have applied labels/state.
        // Never turn it into a retryable, definitive no-effect conflict.
        if reply.response.status() == 409 {
            return Err(uncertain(
                "GitLab conflict can have partially applied fields; reconcile without mutation replay",
                &ctx.redactor(),
            ));
        }
        if let HttpDecision::Finished(outcome) =
            classify_http(reply.context, &reply.response, &ctx.redactor())
        {
            return Err(outcome);
        }
        if reply.response.status() != status {
            return Err(invalid(ctx));
        }
        if status == 204 {
            Ok(Value::Null)
        } else {
            crate::run_store::decode(reply.response.body()).map_err(|_| invalid(ctx))
        }
    }
    pub(super) async fn create(
        &self,
        ctx: &TrackerContext<'_>,
        fields: &CreateFields,
    ) -> NativeResult<IssueCallOutcome> {
        if !fields.provider_fields.is_empty() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab optional create fields, imports, discussion resolution, and epic mappings are not silently supplied",
            ));
        }
        if let Some(status) = &fields.status
            && state(ctx, status)? != "opened"
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab creates opened issues; closed creation would require another mutation",
            ));
        }
        let assignees = users(ctx, &fields.assignees)?;
        let label_names = labels(ctx, &fields.labels)?;
        let mut body = json!({"title":fields.title,"issue_type":"issue"});
        if let Some(text) = &fields.description {
            validate_literal_text(ctx, text)?;
            body["description"] = text.clone().into();
        }
        if !fields.labels.is_empty() {
            body["labels"] = label_names.into();
        }
        if !assignees.is_empty() {
            body["assignee_ids"] = json!(assignees);
        }
        let project = self.project(ctx).await?;
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &project.id.to_string(), &["issues"], &[])?,
                &body,
                201,
            )
            .await?;
        let record = self.record(ctx, &project, value)?;
        if record.title != fields.title
            || record.status.name.as_deref() != Some("opened")
            || fields
                .description
                .as_ref()
                .is_some_and(|text| record.description.as_deref().unwrap_or("") != text)
            || !fields.labels.is_empty()
                && !fields
                    .labels
                    .iter()
                    .all(|name| record.labels.iter().any(|l| l.name == *name))
            || !fields.assignees.is_empty() && !confirms_users(&record, &fields.assignees)
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    pub(super) async fn update(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        patch: &IssuePatch,
    ) -> NativeResult<IssueCallOutcome> {
        if !patch.provider_fields.is_empty() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "unsupported GitLab fields are not translated into labels, imports, lock-version assumptions, or workflow state",
            ));
        }
        let iid = number(ctx, issue)?.to_string();
        let mut body = Map::new();
        if let Some(title) = &patch.title {
            body.insert("title".into(), title.clone().into());
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => {
                body.insert("description".into(), "".into());
            }
            FieldPatch::Set(text) => {
                validate_literal_text(ctx, text)?;
                body.insert("description".into(), text.clone().into());
            }
        }
        if let Some(patch) = &patch.labels {
            match patch {
                CollectionPatch::Set { values } => {
                    body.insert("labels".into(), labels(ctx, values)?.into());
                }
                CollectionPatch::Delta { add, remove } => {
                    if !add.is_empty() {
                        body.insert("add_labels".into(), labels(ctx, add)?.into());
                    }
                    if !remove.is_empty() {
                        body.insert("remove_labels".into(), labels(ctx, remove)?.into());
                    }
                }
            }
        }
        if let Some(assignees) = &patch.assignees {
            let CollectionPatch::Set { values } = assignees else {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "GitLab has no admitted atomic incremental assignee mutation; no whole-list read-modify-write or forced claim was substituted",
                ));
            };
            body.insert("assignee_ids".into(), json!(users(ctx, values)?));
        }
        let project = self.project(ctx).await?;
        let before = self.get_in(ctx, &project, issue).await?;
        let value = self
            .write(
                ctx,
                HttpMethod::Put,
                self.target(ctx, &project.id.to_string(), &["issues", &iid], &[])?,
                &body.into(),
                200,
            )
            .await?;
        let record = self.record(ctx, &project, value)?;
        let description_ok = match &patch.description {
            FieldPatch::Omitted => true,
            FieldPatch::Clear => record.description.as_deref().is_none_or(str::is_empty),
            FieldPatch::Set(text) => record.description.as_deref().unwrap_or("") == text,
        };
        if record.reference != before.reference
            || !description_ok
            || patch
                .title
                .as_ref()
                .is_some_and(|title| record.title != *title)
            || patch
                .labels
                .as_ref()
                .is_some_and(|p| !confirms_labels(&record, p))
            || matches!(&patch.assignees,Some(CollectionPatch::Set {values}) if !confirms_users(&record,values))
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    pub(super) async fn transition(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        status: &NativeStatus,
    ) -> NativeResult<IssueCallOutcome> {
        let state = state(ctx, status)?;
        let iid = number(ctx, issue)?.to_string();
        let project = self.project(ctx).await?;
        let before = self.get_in(ctx, &project, issue).await?;
        let value = self
            .write(
                ctx,
                HttpMethod::Put,
                self.target(ctx, &project.id.to_string(), &["issues", &iid], &[])?,
                &json!({"state_event":if state=="closed"{"close"}else{"reopen"}}),
                200,
            )
            .await?;
        let record = self.record(ctx, &project, value)?;
        if record.reference != before.reference || record.status.name.as_ref() != Some(&state) {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
}
