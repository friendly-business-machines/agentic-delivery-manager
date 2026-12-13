use super::*;
use crate::issues::classification::{HttpDecision, classify_http, uncertain};
use serde_json::{Map, json};
fn ids(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<Vec<u64>> {
    values.iter().map(|s|s.parse::<u64>().ok().filter(|n|*n>0&&n.to_string()==*s).ok_or_else(||reject(ctx,ErrorKind::InvalidInput,"Gitea label write selectors are canonical positive native API IDs, not names"))).collect()
}
fn state(ctx: &TrackerContext<'_>, status: &NativeStatus) -> NativeResult<String> {
    statuses(ctx, std::slice::from_ref(status))?.ok_or_else(|| invalid(ctx))
}
fn names_match(record: &IssueRecord, expected: &[String]) -> bool {
    record.assignees.len() == expected.len()
        && expected.iter().all(|name| {
            record
                .assignees
                .iter()
                .any(|u| u.name.eq_ignore_ascii_case(name))
        })
}
fn labels_match(labels: &[MetadataEntry], patch: &CollectionPatch) -> bool {
    let has = |id: &str| labels.iter().any(|l| l.id == id);
    match patch {
        CollectionPatch::Set { values } => {
            labels.len() == values.len() && values.iter().all(|id| has(id))
        }
        CollectionPatch::Delta { add, remove } => {
            add.iter().all(|id| has(id)) && remove.iter().all(|id| !has(id))
        }
    }
}
impl GiteaAdapter {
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
                .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "invalid Gitea JSON mutation"))?
        };
        let reply = ctx
            .http(&self.client, request, RequestRole::Mutation)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        // Release 1.24 EditIssue commits title/body before later assignment/state
        // checks, including a possible 403. Create can create before close fails 412.
        // These are not authoritative no-effect failures or mutation retry permits.
        if !(200..300).contains(&reply.response.status())
            && !matches!(reply.response.status(), 401 | 429)
        {
            return Err(uncertain(
                "Gitea native rejection may follow partially applied fields/creation; reconcile without replay",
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
                "unsupported Gitea create fields are not silently sent, approximated, or discarded",
            ));
        }
        let label_ids = ids(ctx, &fields.labels)?;
        let state = fields.status.as_ref().map(|s| state(ctx, s)).transpose()?;
        let mut body = json!({"title":fields.title});
        if let Some(text) = &fields.description {
            body["body"] = text.clone().into();
        }
        if !fields.labels.is_empty() {
            body["labels"] = json!(label_ids);
        }
        if !fields.assignees.is_empty() {
            body["assignees"] = json!(fields.assignees);
        }
        if let Some(state) = &state {
            body["closed"] = json!(state == "closed");
        }
        let data = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &["issues"], &[])?,
                &body,
                201,
            )
            .await?;
        let record = self.record(ctx, data)?;
        if record.title != fields.title
            || fields
                .description
                .as_ref()
                .is_some_and(|body| record.description.as_ref() != Some(body))
            || state
                .as_ref()
                .is_some_and(|state| record.status.name.as_ref() != Some(state))
            || !fields.labels.is_empty()
                && !fields
                    .labels
                    .iter()
                    .all(|id| record.labels.iter().any(|l| l.id == *id))
            || !fields.assignees.is_empty() && !names_match(&record, &fields.assignees)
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
                "unsupported Gitea edit fields are not mapped to native workflow or labels",
            ));
        }
        if let Some(labels) = &patch.labels {
            if patch.title.is_some() || !patch.description.is_omitted() || patch.assignees.is_some()
            {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "Gitea 1.24 edit schema has no labels; combined label and ordinary edits require multiple writes and are not emulated",
                ));
            }
            return self.label_update(ctx, issue, labels).await;
        }
        let n = number(ctx, issue)?.to_string();
        let mut body = Map::new();
        if let Some(title) = &patch.title {
            body.insert("title".into(), title.clone().into());
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => {
                body.insert("body".into(), "".into());
            }
            FieldPatch::Set(text) => {
                body.insert("body".into(), text.clone().into());
            }
        }
        if let Some(assignees) = &patch.assignees {
            let CollectionPatch::Set { values } = assignees else {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "Gitea native assignment edit replaces the scalar/list; incremental claims/read-modify-write are not substituted",
                ));
            };
            body.insert("assignees".into(), json!(values));
        }
        let before = self.get(ctx, issue).await?;
        let data = self
            .write(
                ctx,
                HttpMethod::Patch,
                self.target(ctx, &["issues", &n], &[])?,
                &body.into(),
                201,
            )
            .await?;
        let record = self.record(ctx, data)?;
        let body_ok = match &patch.description {
            FieldPatch::Omitted => true,
            FieldPatch::Clear => record.description.as_deref() == Some(""),
            FieldPatch::Set(body) => record.description.as_ref() == Some(body),
        };
        if record.reference != before.reference
            || !body_ok
            || patch
                .title
                .as_ref()
                .is_some_and(|title| record.title != *title)
            || matches!(&patch.assignees,Some(CollectionPatch::Set {values}) if !names_match(&record,values))
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    async fn label_update(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        patch: &CollectionPatch,
    ) -> NativeResult<IssueCallOutcome> {
        let n = number(ctx, issue)?.to_string();
        let mut tail = vec!["issues", n.as_str(), "labels"];
        let label_id;
        let (method, body, status) = match patch {
            CollectionPatch::Set { values } => {
                (HttpMethod::Put, json!({"labels":ids(ctx,values)?}), 200)
            }
            CollectionPatch::Delta { add, remove } => {
                if !add.is_empty() && !remove.is_empty() || remove.len() > 1 {
                    return Err(reject(
                        ctx,
                        ErrorKind::Unsupported,
                        "Gitea mixed/multi-remove label delta needs multiple mutations; no whole-list replacement is substituted",
                    ));
                }
                if let Some(id) = remove.first() {
                    ids(ctx, remove)?;
                    label_id = id.clone();
                    tail.push(&label_id);
                    (HttpMethod::Delete, Value::Null, 204)
                } else {
                    (HttpMethod::Post, json!({"labels":ids(ctx,add)?}), 200)
                }
            }
        };
        let target = self.target(ctx, &tail, &[])?;
        let before = self.get(ctx, issue).await?;
        let data = self.write(ctx, method, target, &body, status).await?;
        if status == 200 {
            let native: Vec<Label> = serde_json::from_value(data).map_err(|_| invalid(ctx))?;
            let labels = native
                .into_iter()
                .map(|l| l.entry(ctx))
                .collect::<NativeResult<Vec<_>>>()?;
            if !labels_match(&labels, patch) {
                return Err(invalid(ctx));
            }
        }
        let record = self.get(ctx, &before.reference).await?;
        if record.reference != before.reference || !labels_match(&record.labels, patch) {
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
        let n = number(ctx, issue)?.to_string();
        let before = self.get(ctx, issue).await?;
        let data = self
            .write(
                ctx,
                HttpMethod::Patch,
                self.target(ctx, &["issues", &n], &[])?,
                &json!({"state":state}),
                201,
            )
            .await?;
        let record = self.record(ctx, data)?;
        if record.reference != before.reference || record.status.name.as_ref() != Some(&state) {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
}
