use super::*;
fn csv(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<String> {
    if values
        .iter()
        .any(|s| s.trim() != s || s.contains(',') || s.contains('\0'))
    {
        return Err(unsupported(
            ctx,
            "Beads CSV filter cannot represent this literal native value exactly",
        ));
    }
    Ok(values.join(","))
}
impl BeadsAdapter {
    pub(super) async fn list(
        &self,
        ctx: &TrackerContext<'_>,
        query: &IssueQuery,
    ) -> NativeResult<IssueCallOutcome> {
        if query.page.continuation.is_some() {
            return Err(unsupported(
                ctx,
                "Beads embedded/direct-server CLI has no offset continuation; it returns explicit bounded incompleteness instead",
            ));
        }
        if query.assignees.len() > 1 {
            return Err(unsupported(ctx, "Beads has one native assignee filter"));
        }
        let search = query.text.is_some();
        if search && query.parent.is_some() {
            return Err(unsupported(
                ctx,
                "Beads search cannot combine the native parent filter; no filter was dropped",
            ));
        }
        let mut args = NativeArgs::beads_v1()
            .word(if search { "search" } else { "list" })
            .unwrap()
            .option_value("--limit", &(query.page.size + 1).to_string())
            .unwrap();
        if let Some(text) = &query.text {
            args = args
                .option_value("--query", text)
                .map_err(|e| process_error(ctx, e))?;
        }
        if !query.statuses.is_empty() {
            let mut states = Vec::new();
            for s in &query.statuses {
                if s.id.is_some() {
                    return Err(unsupported(ctx, "Beads states use native names, not UUIDs"));
                }
                states.push(
                    s.name
                        .clone()
                        .ok_or_else(|| input(ctx, "Beads status name is required"))?,
                );
            }
            args = args.option_value("--status", &csv(ctx, &states)?).unwrap();
        }
        if !query.labels.is_empty() {
            args = args
                .option_value("--label", &csv(ctx, &query.labels)?)
                .unwrap();
        }
        if let Some(assignee) = query.assignees.first() {
            args = args
                .option_value("--assignee", assignee)
                .map_err(|e| process_error(ctx, e))?;
        }
        if let Some(parent) = &query.parent {
            args = args
                .option_value("--parent", local_id(ctx, parent)?)
                .unwrap();
        }
        let data = self.json(ctx, args).await?;
        let raw = data
            .as_array()
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
        if raw.len() > query.page.size as usize + 1 {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let truncated = raw.len() > query.page.size as usize;
        let mut items = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for value in raw.iter().take(query.page.size as usize) {
            let issue: NativeIssue = serde_json::from_value(value.clone())
                .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
            if !ids.insert(issue.id.clone()) {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            items.push(issue.record(ctx)?);
        }
        Ok(success(
            ctx,
            ResultData::Issues(Page {
                items,
                continuation: None,
                completeness: if truncated {
                    Completeness::Incomplete {reason:"native CLI limit reached; embedded/direct-server v1.4.0 has no offset continuation and was not rescanned".into()}
                } else {
                    Completeness::Complete
                },
            }),
        ))
    }
    pub(super) async fn get(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
    ) -> NativeResult<IssueRecord> {
        let id = local_id(ctx, issue)?;
        let args = NativeArgs::beads_v1()
            .word("show")
            .unwrap()
            .positional(id)
            .map_err(|e| process_error(ctx, e))?;
        let data = self.json(ctx, args).await?;
        let rows = data
            .as_array()
            .filter(|a| a.len() == 1)
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let native: NativeIssue = serde_json::from_value(rows[0].clone())
            .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
        if native.id != id {
            return Err(input(
                ctx,
                "Beads returned a different or abbreviated native ID; a frozen reference was not rewritten",
            ));
        }
        native.record(ctx)
    }
    pub(super) async fn metadata(
        &self,
        ctx: &TrackerContext<'_>,
        categories: &[MetadataKind],
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        if page.continuation.is_some() {
            return Err(unsupported(
                ctx,
                "Beads metadata continuation is unavailable in this adapter stage",
            ));
        }
        let mut metadata = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            let names = match category {
                MetadataKind::Statuses => self.statuses(ctx).await?,
                MetadataKind::Fields => vec![
                    "title".into(),
                    "description".into(),
                    "status".into(),
                    "labels".into(),
                    "assignee".into(),
                ],
                MetadataKind::Relationships => {
                    vec!["blocks".into(), "related".into(), "parent-child".into()]
                }
                MetadataKind::Labels | MetadataKind::Assignees => {
                    metadata.unavailable.insert(
                        *category,
                        "native enumeration for this metadata category is not implemented yet"
                            .into(),
                    );
                    continue;
                }
            };
            let truncated = names.len() > page.size as usize;
            metadata.categories.insert(*category,Page {items:names.into_iter().take(page.size as usize).map(|name|MetadataEntry {id:name.clone(),name}).collect(),continuation:None,completeness:if truncated {Completeness::Incomplete {reason:"metadata page is bounded; continuation is unavailable in this adapter stage".into()}}else{Completeness::Complete}});
        }
        Ok(success(ctx, ResultData::Metadata(metadata)))
    }
    pub(super) async fn statuses(&self, ctx: &TrackerContext<'_>) -> NativeResult<Vec<String>> {
        let data = self
            .json(
                ctx,
                NativeArgs::beads_v1()
                    .word("config")
                    .unwrap()
                    .word("get")
                    .unwrap()
                    .positional("status.custom")
                    .unwrap(),
            )
            .await?;
        if data.get("key").and_then(|v| v.as_str()) != Some("status.custom") {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let value = data
            .get("value")
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let mut states: Vec<String> = [
            "open",
            "in_progress",
            "blocked",
            "deferred",
            "closed",
            "pinned",
            "hooked",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for token in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let name = if let Some((name, category)) = token.split_once(':') {
                if !matches!(category, "active" | "wip" | "done" | "frozen") {
                    return Err(invalid_response(read_context(ctx), &ctx.redactor()));
                }
                name
            } else {
                token
            };
            if !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                || states.len() >= 57
                || states.iter().any(|s| s == name)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            states.push(name.into());
        }
        Ok(states)
    }
}
