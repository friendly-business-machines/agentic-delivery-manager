use super::*;
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u32,
    skip: u64,
}
pub(super) fn cursor(ctx: &TrackerContext<'_>, page: &PageRequest) -> NativeResult<(u64, String)> {
    let mut action = ctx.prepared.request.action.clone();
    match &mut action {
        IssueAction::List { query } => query.page.continuation = None,
        IssueAction::Metadata { page, .. }
        | IssueAction::CommentsList { page, .. }
        | IssueAction::RelationsList { page, .. } => page.continuation = None,
        _ => return Err(input(ctx, "operation has no collection cursor")),
    }
    let fingerprint = issue_digest(&(
        &ctx.prepared.request.connection,
        &ctx.prepared.connection_fingerprint,
        action,
    ))
    .map_err(|_| input(ctx, "cannot bind Backlog.md query cursor"))?;
    let skip = if let Some(token) = &page.continuation {
        if token.query_fingerprint != fingerprint {
            return Err(input(
                ctx,
                "Backlog.md cursor belongs to another frozen query",
            ));
        }
        let cursor: Cursor = crate::run_store::decode(token.opaque.as_bytes())
            .map_err(|_| input(ctx, "invalid Backlog.md continuation"))?;
        if cursor.version != 1 || cursor.skip > 9_007_199_254_740_991 {
            return Err(input(ctx, "unsupported Backlog.md continuation window"));
        }
        cursor.skip
    } else {
        0
    };
    Ok((skip, fingerprint))
}
fn continuation(skip: u64, fingerprint: &str) -> Continuation {
    Continuation {
        opaque: serde_json::to_string(&Cursor { version: 1, skip }).unwrap(),
        query_fingerprint: fingerprint.into(),
    }
}
pub(super) fn local_page<T>(
    items: Vec<T>,
    page: &PageRequest,
    skip: u64,
    fingerprint: &str,
) -> Page<T> {
    let total = items.len() as u64;
    let size = u64::from(page.size);
    let end = skip.saturating_add(size).min(total);
    let next = (end < total).then(|| continuation(end, fingerprint));
    Page {
        items: items
            .into_iter()
            .skip(usize::try_from(skip).unwrap_or(usize::MAX))
            .take(page.size as usize)
            .collect(),
        completeness: if next.is_some() {
            Completeness::More
        } else {
            Completeness::Complete
        },
        continuation: next,
    }
}
fn csv(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<String> {
    if values
        .iter()
        .any(|v| v.trim() != v || v.contains(',') || v.contains('\0'))
    {
        return Err(unsupported(
            ctx,
            "Backlog.md CSV flags cannot represent the requested literal value exactly",
        ));
    }
    Ok(values.join(","))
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
impl BacklogMdAdapter {
    pub(super) async fn list(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        query: &IssueQuery,
    ) -> NativeResult<IssueCallOutcome> {
        let (skip, fingerprint) = cursor(ctx, &query.page)?;
        let search = query.text.is_some()
            && query.labels.is_empty()
            && query.assignees.is_empty()
            && query.parent.is_none();
        let base = if search {
            NativeArgs::new()
                .word("search")
                .unwrap()
                .option_value("--type", "task")
                .unwrap()
        } else {
            NativeArgs::new()
                .word("task")
                .unwrap()
                .word("list")
                .unwrap()
        };
        let mut args = base
            .flag("--json")
            .unwrap()
            .option_value("--max-count", &query.page.size.to_string())
            .unwrap()
            .option_value("--skip", &skip.to_string())
            .unwrap();
        if let Some(text) = &query.text
            && !search
        {
            args = args
                .option_value("--search", text)
                .map_err(|e| process_error(ctx, RequestRole::Read, e))?;
        }
        let mut statuses = Vec::new();
        for status in &query.statuses {
            if status.id.is_some() {
                return Err(unsupported(
                    ctx,
                    "Backlog.md states use native names, not state UUIDs",
                ));
            }
            let name = status
                .name
                .as_ref()
                .ok_or_else(|| input(ctx, "Backlog.md state name is required"))?;
            if !config.statuses.contains(name) {
                return Err(input(ctx, "Backlog.md requested state is not configured"));
            }
            statuses.push(name.clone());
        }
        if !statuses.is_empty() {
            args = args
                .option_value("--status", &csv(ctx, &statuses)?)
                .unwrap();
        }
        if !query.labels.is_empty() {
            args = args
                .option_value("--labels", &csv(ctx, &query.labels)?)
                .unwrap();
        }
        if query.assignees.len() > 1 {
            return Err(unsupported(
                ctx,
                "Backlog.md native list accepts only one assignee filter",
            ));
        }
        if let Some(assignee) = query.assignees.first() {
            if assignee.trim() != assignee {
                return Err(input(
                    ctx,
                    "Backlog.md assignee filter must be a literal native handle",
                ));
            }
            args = args
                .option_value("--assignee", assignee)
                .map_err(|e| process_error(ctx, RequestRole::Read, e))?;
        }
        if let Some(parent) = &query.parent {
            args = args
                .option_value("--parent", local_id(ctx, config, parent)?)
                .unwrap();
        }
        if search {
            args = args
                .end_value(query.text.as_deref().unwrap())
                .map_err(|e| process_error(ctx, RequestRole::Read, e))?;
        }
        let value = self.json(ctx, args).await?;
        if value.get("kind").and_then(|v| v.as_str())
            != Some(if search { "search" } else { "task-list" })
        {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let raw: Vec<_> = if search {
            value
                .get("results")
                .and_then(|v| v.as_array())
                .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?
                .iter()
                .map(|row| {
                    if row.get("type").and_then(|v| v.as_str()) != Some("task") {
                        return Err(invalid_response(read_context(ctx), &ctx.redactor()));
                    }
                    row.get("data")
                        .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))
                })
                .collect::<NativeResult<Vec<_>>>()?
        } else {
            value
                .get("tasks")
                .and_then(|v| v.as_array())
                .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?
                .iter()
                .collect()
        };
        if raw.len() > query.page.size as usize {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        let mut items = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for value in raw {
            if value.get("parentTaskId").is_none() {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            let task: Task = serde_json::from_value(value.clone())
                .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
            if !ids.insert(task.id.clone()) {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            items.push(task.record(ctx, config, false)?);
        }
        let total = value.get("total");
        let next = value.get("nextSkip");
        let end = skip
            .checked_add(items.len() as u64)
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let next = match (total, next) {
            (None, None) if skip == 0 || items.is_empty() => None,
            (Some(total), Some(next)) => {
                let total = total
                    .as_u64()
                    .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
                if end > total && !items.is_empty() {
                    return Err(invalid_response(read_context(ctx), &ctx.redactor()));
                }
                if next.is_null() {
                    if end < total {
                        return Err(invalid_response(read_context(ctx), &ctx.redactor()));
                    }
                    None
                } else {
                    let next = next
                        .as_u64()
                        .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
                    if next != end
                        || next <= skip
                        || next >= total
                        || items.len() != query.page.size as usize
                    {
                        return Err(invalid_response(read_context(ctx), &ctx.redactor()));
                    }
                    Some(continuation(next, &fingerprint))
                }
            }
            _ => return Err(invalid_response(read_context(ctx), &ctx.redactor())),
        };
        Ok(success(
            ctx,
            ResultData::Issues(Page {
                items,
                completeness: if next.is_some() {
                    Completeness::More
                } else {
                    Completeness::Complete
                },
                continuation: next,
            }),
        ))
    }
    pub(super) fn metadata(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        categories: &[MetadataKind],
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let (skip, fingerprint) = cursor(ctx, page)?;
        let mut data = Metadata {
            categories: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        for category in categories {
            let names = match category {
                MetadataKind::Statuses => config.statuses.clone(),
                MetadataKind::Labels => config.labels.clone(),
                MetadataKind::Fields => vec![
                    "title".into(),
                    "description".into(),
                    "status".into(),
                    "labels".into(),
                    "assignees".into(),
                ],
                MetadataKind::Assignees => {
                    data.unavailable.insert(*category,"Backlog.md has free-form assignee handles, not an enumerable user roster; default_assignee is not a roster".into());
                    continue;
                }
                MetadataKind::Relationships => vec!["blocked_by".into(), "child_of".into()],
            };
            let entries = names
                .into_iter()
                .map(|name| MetadataEntry {
                    id: name.clone(),
                    name,
                })
                .collect();
            data.categories
                .insert(*category, local_page(entries, page, skip, &fingerprint));
        }
        Ok(success(ctx, ResultData::Metadata(data)))
    }
}
