use super::*;
fn option(
    ctx: &TrackerContext<'_>,
    args: NativeArgs,
    key: &str,
    value: &str,
) -> NativeResult<NativeArgs> {
    args.option_value(key, value)
        .map_err(|e| process_error(ctx, e))
}
fn labels(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<String> {
    if values
        .iter()
        .any(|v| v.trim() != v || v.contains(',') || v.contains('\0'))
    {
        return Err(unsupported(
            ctx,
            "Beads cannot represent this literal label in its native CSV grammar",
        ));
    }
    Ok(values.join(","))
}
fn assignee<'a>(ctx: &TrackerContext<'_>, values: &'a [String]) -> NativeResult<&'a str> {
    if values.len() > 1 {
        return Err(unsupported(
            ctx,
            "Beads has one native assignee; multiple assignees were not reduced to one",
        ));
    }
    Ok(values.first().map_or("", String::as_str))
}
fn description(
    ctx: &TrackerContext<'_>,
    args: NativeArgs,
    value: &str,
) -> NativeResult<NativeArgs> {
    if value == "-" {
        return Err(unsupported(
            ctx,
            "Beads interprets a literal '-' description as stdin; the requested literal body was not substituted",
        ));
    }
    option(ctx, args, "--description", value)
}
fn state<'a>(
    ctx: &TrackerContext<'_>,
    status: &'a NativeStatus,
    states: &[String],
) -> NativeResult<&'a str> {
    if status.id.is_some() {
        return Err(unsupported(ctx, "Beads states use native names, not UUIDs"));
    }
    status
        .name
        .as_deref()
        .filter(|name| states.iter().any(|s| s == name))
        .ok_or_else(|| input(ctx, "Beads requested state is not in native metadata"))
}
impl BeadsAdapter {
    pub(super) async fn mutation_json(
        &self,
        ctx: &TrackerContext<'_>,
        args: NativeArgs,
    ) -> NativeResult<serde_json::Value> {
        let args = args.flag("--json").unwrap();
        let reply = ctx
            .process(&self.port, args, RequestRole::Mutation)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        if reply.output.exit != 0 {
            return Err(uncertain(
                "Beads mutation exited without complete attributable success; no native write was replayed",
                &ctx.redactor(),
            ));
        }
        let value: serde_json::Value =
            crate::run_store::decode(reply.output.stdout()).map_err(|_| {
                uncertain(
                    "Beads mutation result is malformed or lost; reconcile without replay",
                    &ctx.redactor(),
                )
            })?;
        if value.get("schema_version").and_then(|v| v.as_u64()) != Some(1)
            || value.get("error").is_some()
        {
            return Err(uncertain(
                "Beads mutation result has no supported success envelope",
                &ctx.redactor(),
            ));
        }
        value.get("data").cloned().ok_or_else(|| {
            uncertain(
                "Beads mutation result has no required data",
                &ctx.redactor(),
            )
        })
    }
    pub(super) async fn create(
        &self,
        ctx: &TrackerContext<'_>,
        fields: &CreateFields,
    ) -> NativeResult<IssueCallOutcome> {
        if !fields.provider_fields.is_empty() {
            return Err(unsupported(
                ctx,
                "Beads create does not implement the requested provider-specific fields; nothing was written",
            ));
        }
        let mut args = option(
            ctx,
            NativeArgs::beads_v1()
                .word("create")
                .unwrap()
                .option_value("--repo", ".")
                .unwrap(),
            "--title",
            &fields.title,
        )?;
        if let Some(body) = &fields.description {
            args = description(ctx, args, body)?;
        }
        if !fields.labels.is_empty() {
            args = option(ctx, args, "--labels", &labels(ctx, &fields.labels)?)?;
        }
        if !fields.assignees.is_empty() {
            args = option(ctx, args, "--assignee", assignee(ctx, &fields.assignees)?)?;
        }
        // This strict read verifies that the existing store is readable, not open-or-
        // create. Native schema/metadata is never initialized as a side effect here.
        let states = self.statuses(ctx).await?;
        if let Some(status) = &fields.status {
            args = option(ctx, args, "--status", state(ctx, status, &states)?)?;
        }
        let data = self.mutation_json(ctx, args).await?;
        let native: NativeIssue = serde_json::from_value(data).map_err(|_| {
            uncertain(
                "Beads create acknowledgement lacks a native issue",
                &ctx.redactor(),
            )
        })?;
        let record = native.record(ctx)?;
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    pub(super) async fn update(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        patch: &IssuePatch,
    ) -> NativeResult<IssueCallOutcome> {
        if !patch.provider_fields.is_empty() {
            return Err(unsupported(
                ctx,
                "Beads update does not implement these provider-specific fields; nothing was partially applied",
            ));
        }
        let id = local_id(ctx, issue)?;
        let mut args = NativeArgs::beads_v1()
            .word("update")
            .unwrap()
            .positional(id)
            .unwrap();
        if let Some(title) = &patch.title {
            args = option(ctx, args, "--title", title)?;
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => args = description(ctx, args, "")?,
            FieldPatch::Set(value) => args = description(ctx, args, value)?,
        }
        if let Some(patch) = &patch.labels {
            match patch {
                CollectionPatch::Set { values } => {
                    args = option(ctx, args, "--set-labels", &labels(ctx, values)?)?
                }
                CollectionPatch::Delta { add, remove } => {
                    if !add.is_empty() {
                        args = option(ctx, args, "--add-label", &labels(ctx, add)?)?
                    }
                    if !remove.is_empty() {
                        args = option(ctx, args, "--remove-label", &labels(ctx, remove)?)?
                    }
                }
            }
        }
        if let Some(patch) = &patch.assignees {
            match patch {
                CollectionPatch::Set { values } => {
                    args = option(ctx, args, "--assignee", assignee(ctx, values)?)?
                }
                CollectionPatch::Delta { .. } => {
                    return Err(unsupported(
                        ctx,
                        "Beads scalar assignee has no native incremental add/remove operation",
                    ));
                }
            }
        }
        self.get(ctx, issue).await?;
        self.update_result(ctx, issue, args).await
    }
    pub(super) async fn transition(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        status: &NativeStatus,
    ) -> NativeResult<IssueCallOutcome> {
        let id = local_id(ctx, issue)?;
        let states = self.statuses(ctx).await?;
        let args = option(
            ctx,
            NativeArgs::beads_v1()
                .word("update")
                .unwrap()
                .positional(id)
                .unwrap(),
            "--status",
            state(ctx, status, &states)?,
        )?;
        self.get(ctx, issue).await?;
        self.update_result(ctx, issue, args).await
    }
    async fn update_result(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        args: NativeArgs,
    ) -> NativeResult<IssueCallOutcome> {
        let data = self.mutation_json(ctx, args).await?;
        let rows = data.as_array().filter(|a| a.len() == 1).ok_or_else(|| {
            uncertain(
                "Beads update acknowledgement is missing its one native issue",
                &ctx.redactor(),
            )
        })?;
        let native: NativeIssue = serde_json::from_value(rows[0].clone()).map_err(|_| {
            uncertain(
                "Beads update acknowledgement lacks required native fields",
                &ctx.redactor(),
            )
        })?;
        let record = native.record(ctx)?;
        if record.reference != *issue {
            return Err(uncertain(
                "Beads update receipt references a different native target",
                &ctx.redactor(),
            ));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
}
