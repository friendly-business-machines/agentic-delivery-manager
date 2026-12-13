use super::*;
fn unsupported(ctx: &TrackerContext<'_>, reason: &str) -> IssueCallOutcome {
    failure(
        ctx.prepared.request.action.operation(),
        ErrorKind::Unsupported,
        None,
        reason.into(),
        false,
        &ctx.redactor(),
    )
}
fn csv(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<String> {
    if values
        .iter()
        .any(|v| v.trim() != v || v.contains(',') || v.contains('\0'))
    {
        return Err(unsupported(
            ctx,
            "Backlog.md native CSV cannot represent this literal label/assignee exactly",
        ));
    }
    Ok(values.join(","))
}
fn option(
    ctx: &TrackerContext<'_>,
    args: NativeArgs,
    name: &str,
    value: &str,
) -> NativeResult<NativeArgs> {
    args.option_value(name, value)
        .map_err(|e| process_error(ctx, RequestRole::Read, e))
}
fn state<'a>(
    ctx: &TrackerContext<'_>,
    config: &Configuration,
    status: &'a NativeStatus,
) -> NativeResult<&'a str> {
    if status.id.is_some() {
        return Err(unsupported(
            ctx,
            "Backlog.md transition requires a native state name, not a UUID",
        ));
    }
    let name = status
        .name
        .as_deref()
        .filter(|name| config.statuses.iter().any(|s| s == name))
        .ok_or_else(|| input(ctx, "Backlog.md state is not configured"))?;
    Ok(name)
}
fn plain_id(output: &NativeOutput) -> Option<&str> {
    if output.exit != 0 {
        return None;
    }
    let text = std::str::from_utf8(output.stdout()).ok()?;
    let mut lines = text.lines();
    let first = lines.next()?;
    let header = if first.starts_with("File: ") {
        if lines.next() != Some("") {
            return None;
        }
        lines.next()?
    } else {
        first
    };
    let (id, _title) = header.strip_prefix("Task ")?.split_once(" - ")?;
    valid_id(id).then_some(id)
}
impl BacklogMdAdapter {
    pub(super) async fn create(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        fields: &CreateFields,
    ) -> NativeResult<IssueCallOutcome> {
        if !fields.provider_fields.is_empty() {
            return Err(unsupported(
                ctx,
                "Backlog.md create does not implement these provider-specific fields; nothing was written",
            ));
        }
        let mut args = NativeArgs::new()
            .word("task")
            .unwrap()
            .word("create")
            .unwrap()
            .flag("--plain")
            .unwrap();
        if let Some(description) = &fields.description {
            args = option(ctx, args, "--description", description)?;
        }
        if let Some(status) = &fields.status {
            args = option(ctx, args, "--status", state(ctx, config, status)?)?;
        }
        if !fields.labels.is_empty() {
            args = option(ctx, args, "--labels", &csv(ctx, &fields.labels)?)?;
        }
        if !fields.assignees.is_empty() {
            args = option(ctx, args, "--assignee", &csv(ctx, &fields.assignees)?)?;
        }
        args = args
            .end_value(&fields.title)
            .map_err(|e| process_error(ctx, RequestRole::Read, e))?;
        let reply = ctx
            .process(&self.port, args, RequestRole::Mutation)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        let id=plain_id(&reply.output).filter(|id|id.split_once('-').is_some_and(|(prefix,_)|prefix.eq_ignore_ascii_case(&config.prefix))).ok_or_else(||uncertain("Backlog.md create has no attributable pinned plain task ID; reconcile without replay",&ctx.redactor()))?.to_owned();
        drop(reply);
        let issue = IssueRef {
            connection: ctx.prepared.request.connection.clone(),
            provider: Provider::BacklogMd,
            scope: ctx
                .connection
                .scope()
                .map_err(|_| uncertain("Backlog.md create scope is unresolved", &ctx.redactor()))?,
            native: NativeIssueId::Local { id },
        };
        let task = self.get(ctx, config, &issue).await?;
        Ok(success(
            ctx,
            ResultData::Issue(Box::new(task.record(ctx, config, true)?)),
        ))
    }
    pub(super) async fn update(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        patch: &IssuePatch,
    ) -> NativeResult<IssueCallOutcome> {
        if !patch.provider_fields.is_empty() {
            return Err(unsupported(
                ctx,
                "Backlog.md update does not implement these provider-specific fields; nothing was written",
            ));
        }
        let id = local_id(ctx, config, issue)?;
        let mut args = NativeArgs::new()
            .word("task")
            .unwrap()
            .word("edit")
            .unwrap()
            .positional(id)
            .unwrap()
            .flag("--plain")
            .unwrap();
        if let Some(title) = &patch.title {
            args = option(ctx, args, "--title", title)?;
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => args = option(ctx, args, "--description", "")?,
            FieldPatch::Set(value) => args = option(ctx, args, "--description", value)?,
        }
        if let Some(labels) = &patch.labels {
            match labels {
                CollectionPatch::Set { values } if values.is_empty() => {
                    args = args.flag("--clear-labels").unwrap()
                }
                CollectionPatch::Set { values } => {
                    args = option(ctx, args, "--label", &csv(ctx, values)?)?
                }
                CollectionPatch::Delta { add, remove } => {
                    if !add.is_empty() {
                        args = option(ctx, args, "--add-label", &csv(ctx, add)?)?
                    }
                    if !remove.is_empty() {
                        args = option(ctx, args, "--remove-label", &csv(ctx, remove)?)?
                    }
                }
            }
        }
        if let Some(assignees) = &patch.assignees {
            match assignees {
                CollectionPatch::Set { values } => {
                    args = option(ctx, args, "--assignee", &csv(ctx, values)?)?
                }
                CollectionPatch::Delta { .. } => {
                    return Err(unsupported(
                        ctx,
                        "Backlog.md only replaces assignees natively; incremental assignee updates are unsupported",
                    ));
                }
            }
        }
        self.edit(ctx, config, issue, args).await
    }
    pub(super) async fn transition(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        status: &NativeStatus,
    ) -> NativeResult<IssueCallOutcome> {
        let id = local_id(ctx, config, issue)?;
        let args = option(
            ctx,
            NativeArgs::new()
                .word("task")
                .unwrap()
                .word("edit")
                .unwrap()
                .positional(id)
                .unwrap()
                .flag("--plain")
                .unwrap(),
            "--status",
            state(ctx, config, status)?,
        )?;
        self.edit(ctx, config, issue, args).await
    }
    async fn edit(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        args: NativeArgs,
    ) -> NativeResult<IssueCallOutcome> {
        // Confirm this exact qualified reference before editing; human CLI aliases
        // cannot silently rewrite a frozen native target. No old fields form a write.
        self.get(ctx, config, issue).await?;
        let task = self.write_edit(ctx, config, issue, args).await?;
        Ok(success(
            ctx,
            ResultData::Issue(Box::new(task.record(ctx, config, true)?)),
        ))
    }
    pub(super) async fn write_edit(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        args: NativeArgs,
    ) -> NativeResult<Task> {
        let expected = local_id(ctx, config, issue)?;
        let reply = ctx
            .process(&self.port, args, RequestRole::Mutation)
            .await
            .map_err(|e| e.outcome(&ctx.redactor()))?;
        if plain_id(&reply.output) != Some(expected) {
            return Err(uncertain(
                "Backlog.md edit has no attributable pinned plain confirmation; reconcile without replay",
                &ctx.redactor(),
            ));
        }
        drop(reply);
        self.get(ctx, config, issue).await
    }
}
