use super::*;
use serde_json::{Map, Value, json};
fn state(ctx: &TrackerContext<'_>, status: &NativeStatus) -> NativeResult<String> {
    filter_status(ctx, std::slice::from_ref(status))?.ok_or_else(|| invalid(ctx))
}
fn logins(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<()> {
    if values.len() > 10 || values.iter().any(|v| !valid_login(v)) {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "GitHub assignments use at most ten native logins, not numeric user IDs",
        ));
    }
    Ok(())
}
fn same_names(actual: impl Iterator<Item = String>, expected: &[String]) -> bool {
    let a: std::collections::BTreeSet<_> = actual.map(|v| v.to_ascii_lowercase()).collect();
    let b: std::collections::BTreeSet<_> =
        expected.iter().map(|v| v.to_ascii_lowercase()).collect();
    a == b
}
fn target_matches(
    ctx: &TrackerContext<'_>,
    expected: &IssueRef,
    record: &IssueRecord,
) -> NativeResult<()> {
    if expected != &record.reference {
        return Err(invalid(ctx));
    }
    Ok(())
}
fn body_matches(actual: &Option<String>, expected: &str) -> bool {
    actual.as_deref().unwrap_or("") == expected
}
impl GithubAdapter {
    pub(super) async fn write(
        &self,
        ctx: &TrackerContext<'_>,
        method: HttpMethod,
        target: HttpTarget,
        body: &Value,
        status: u16,
    ) -> NativeResult<Value> {
        let request = HttpRequest::new(method, target)
            .github_version(GITHUB_API_VERSION)
            .unwrap();
        let request = if body.is_null() {
            request
        } else {
            request
                .json(body)
                .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "invalid GitHub JSON mutation"))?
        };
        let reply = exchange(ctx, &self.client, request, RequestRole::Mutation).await?;
        if reply.response.status() != status {
            return Err(invalid(ctx));
        }
        Ok(reply.data)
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
                "unimplemented GitHub create fields are not silently discarded",
            ));
        }
        if let Some(status) = &fields.status
            && state(ctx, status)? != "open"
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub creates open issues; closed creation would require an additional mutation",
            ));
        }
        logins(ctx, &fields.assignees)?;
        let mut body = Map::new();
        body.insert("title".into(), fields.title.clone().into());
        if let Some(description) = &fields.description {
            body.insert("body".into(), description.clone().into());
        }
        if !fields.labels.is_empty() {
            body.insert("labels".into(), json!(fields.labels));
        }
        if !fields.assignees.is_empty() {
            body.insert("assignees".into(), json!(fields.assignees));
        }
        let data = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &["issues"], &[])?,
                &body.into(),
                201,
            )
            .await?;
        let record = self.record(ctx, data)?;
        if record.title != fields.title
            || record.status.name.as_deref() != Some("open")
            || fields
                .description
                .as_ref()
                .is_some_and(|b| !body_matches(&record.description, b))
            || !fields.labels.is_empty()
                && !same_names(record.labels.iter().map(|l| l.name.clone()), &fields.labels)
            || !fields.assignees.is_empty()
                && (record.provider_data.contains_key("assignees_unavailable")
                    || !same_names(
                        record.assignees.iter().map(|a| a.name.clone()),
                        &fields.assignees,
                    ))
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
                "GitHub optional/preview provider fields are not silently ignored or mapped to workflow state",
            ));
        }
        if matches!(patch.labels, Some(CollectionPatch::Delta { .. }))
            || matches!(patch.assignees, Some(CollectionPatch::Delta { .. }))
        {
            return self.delta(ctx, issue, patch).await;
        }
        let n = number(ctx, issue)?;
        let mut body = Map::new();
        if let Some(title) = &patch.title {
            body.insert("title".into(), title.clone().into());
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => {
                body.insert("body".into(), Value::Null);
            }
            FieldPatch::Set(text) => {
                body.insert("body".into(), text.clone().into());
            }
        }
        if let Some(CollectionPatch::Set { values }) = &patch.labels {
            body.insert("labels".into(), json!(values));
        }
        if let Some(CollectionPatch::Set { values }) = &patch.assignees {
            logins(ctx, values)?;
            body.insert("assignees".into(), json!(values));
        }
        let target = self.target(ctx, &["issues", &n.to_string()], &[])?;
        let before = self.get(ctx, issue).await?;
        let data = self
            .write(ctx, HttpMethod::Patch, target, &body.into(), 200)
            .await?;
        let record = self.record(ctx, data)?;
        target_matches(ctx, &before.reference, &record)?;
        let description_ok = match &patch.description {
            FieldPatch::Omitted => true,
            FieldPatch::Clear => record.description.as_deref().is_none_or(str::is_empty),
            FieldPatch::Set(text) => body_matches(&record.description, text),
        };
        if !description_ok
            || patch
                .title
                .as_ref()
                .is_some_and(|title| record.title != *title)
            || matches!(&patch.labels,Some(CollectionPatch::Set {values}) if !same_names(record.labels.iter().map(|l|l.name.clone()),values))
            || matches!(&patch.assignees,Some(CollectionPatch::Set {values}) if record.provider_data.contains_key("assignees_unavailable")||!same_names(record.assignees.iter().map(|a|a.name.clone()),values))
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
        let n = number(ctx, issue)?;
        let before = self.get(ctx, issue).await?;
        let data = self
            .write(
                ctx,
                HttpMethod::Patch,
                self.target(ctx, &["issues", &n.to_string()], &[])?,
                &json!({"state":state}),
                200,
            )
            .await?;
        let record = self.record(ctx, data)?;
        target_matches(ctx, &before.reference, &record)?;
        if record.status.name.as_ref() != Some(&state) {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    async fn delta(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        patch: &IssuePatch,
    ) -> NativeResult<IssueCallOutcome> {
        if patch.title.is_some()
            || !patch.description.is_omitted()
            || !patch.provider_fields.is_empty()
            || patch.labels.is_some() && patch.assignees.is_some()
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub incremental collection changes cannot be combined into another native mutation",
            ));
        }
        let labels = patch.labels.is_some();
        let collection = if labels {
            patch.labels.as_ref()
        } else {
            patch.assignees.as_ref()
        };
        let Some(CollectionPatch::Delta { add, remove }) = collection else {
            return Err(invalid(ctx));
        };
        if !add.is_empty() && !remove.is_empty() || labels && remove.len() > 1 {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "this GitHub delta requires multiple native writes; no read-modify-write replacement is substituted",
            ));
        }
        if !labels {
            logins(ctx, add)?;
            logins(ctx, remove)?;
        }
        let n = number(ctx, issue)?.to_string();
        let mut tail = vec![
            "issues",
            n.as_str(),
            if labels { "labels" } else { "assignees" },
        ];
        if labels && let Some(name) = remove.first() {
            tail.push(name);
        }
        let target = self.target(ctx, &tail, &[])?;
        let body = if labels && !remove.is_empty() {
            Value::Null
        } else {
            json!({if labels {"labels"}else{"assignees"}:if add.is_empty(){remove}else{add}})
        };
        let before = self.get(ctx, issue).await?;
        let data = self
            .write(
                ctx,
                if add.is_empty() {
                    HttpMethod::Delete
                } else {
                    HttpMethod::Post
                },
                target,
                &body,
                if !labels && !add.is_empty() { 201 } else { 200 },
            )
            .await?;
        let record = if labels {
            let native: Vec<Label> = serde_json::from_value(data).map_err(|_| invalid(ctx))?;
            let names = native
                .into_iter()
                .map(|l| l.entry(ctx).map(|e| e.name))
                .collect::<NativeResult<Vec<_>>>()?;
            if !delta_confirmed(&names, add, remove) {
                return Err(invalid(ctx));
            }
            self.get(ctx, &before.reference).await?
        } else {
            self.record(ctx, data)?
        };
        target_matches(ctx, &before.reference, &record)?;
        let names: Vec<_> = if labels {
            record.labels.iter().map(|l| l.name.clone()).collect()
        } else {
            if record.provider_data.contains_key("assignees_unavailable") {
                return Err(invalid(ctx));
            }
            record.assignees.iter().map(|a| a.name.clone()).collect()
        };
        if !delta_confirmed(&names, add, remove) {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
}
fn delta_confirmed(names: &[String], add: &[String], remove: &[String]) -> bool {
    add.iter()
        .all(|v| names.iter().any(|n| n.eq_ignore_ascii_case(v)))
        && remove
            .iter()
            .all(|v| !names.iter().any(|n| n.eq_ignore_ascii_case(v)))
}
