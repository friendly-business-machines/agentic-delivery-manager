use super::*;
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NativeComment {
    index: u64,
    body: String,
    created_at: Option<String>,
    author: Option<String>,
}
fn whitespace(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}
fn reserved(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let marker = lower.split("<!--").skip(1).any(|part| {
        let p = part.trim_start_matches(whitespace);
        p.starts_with("comment:") || p.starts_with("comments:")
    });
    marker
        || body
            .split(['\n', '\r', '\u{2028}', '\u{2029}'])
            .any(|line| line.trim_matches(whitespace) == "---")
}
impl Task {
    fn native_comments<'a>(
        &'a self,
        ctx: &TrackerContext<'_>,
    ) -> NativeResult<&'a [NativeComment]> {
        let comments = self
            .comments
            .as_deref()
            .ok_or_else(|| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let mut ids = std::collections::BTreeSet::new();
        for comment in comments {
            if comment.index == 0
                || comment.index > 9_007_199_254_740_991
                || !ids.insert(comment.index)
                || comment.body.trim().is_empty()
                || comment.body.contains('\0')
                || comment
                    .author
                    .as_ref()
                    .is_some_and(|a| a.trim().is_empty() || a.contains('\0'))
            {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
        }
        Ok(comments)
    }
}
impl NativeComment {
    fn record(&self, issue: &IssueRef) -> Comment {
        Comment {
            issue: issue.clone(),
            id: Some(self.index.to_string()),
            body: self.body.clone(),
            author: self.author.as_ref().map(|name| MetadataEntry {
                id: name.clone(),
                name: name.clone(),
            }),
            created_at: self.created_at.clone(),
            system: false,
        }
    }
}
impl BacklogMdAdapter {
    pub(super) async fn comments_list(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let (skip, fingerprint) = pages::cursor(ctx, page)?;
        let task = self.get(ctx, config, issue).await?;
        let comments = task
            .native_comments(ctx)?
            .iter()
            .map(|c| c.record(issue))
            .collect();
        Ok(success(
            ctx,
            ResultData::Comments(pages::local_page(comments, page, skip, &fingerprint)),
        ))
    }
    pub(super) async fn comment_add(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        body: &str,
    ) -> NativeResult<IssueCallOutcome> {
        if reserved(body) || body.contains('\0') {
            return Err(input(
                ctx,
                "Backlog.md comment markers and standalone '---' delimiters are reserved; no comment mutation was sent",
            ));
        }
        let normalized = body.replace("\r\n", "\n");
        let normalized = normalized.trim_matches(whitespace);
        if normalized.is_empty() {
            return Err(input(ctx, "Backlog.md comment body must not be blank"));
        }
        if normalized != body {
            return Err(input(
                ctx,
                "Backlog.md would normalize the requested comment body; refusing lossy Markdown before mutation",
            ));
        }
        let task = self.get(ctx, config, issue).await?;
        let before = task.native_comments(ctx)?;
        let next = before
            .iter()
            .map(|c| c.index)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .filter(|n| *n <= 9_007_199_254_740_991)
            .ok_or_else(|| input(ctx, "Backlog.md comment index cannot be represented safely"))?;
        let args = NativeArgs::new()
            .word("task")
            .unwrap()
            .word("edit")
            .unwrap()
            .positional(local_id(ctx, config, issue)?)
            .unwrap()
            .flag("--plain")
            .unwrap()
            .option_value("--comment", body)
            .map_err(|e| process_error(ctx, RequestRole::Read, e))?;
        let after = self.write_edit(ctx, config, issue, args).await?;
        let after = after.native_comments(ctx)?;
        // The native edit acknowledgement is required independently of this read.
        // Concurrent append/rewrite/changed indices cannot be guessed into attribution.
        if after.len() != before.len() + 1 || before.iter().any(|old| !after.contains(old)) {
            return Err(uncertain(
                "Backlog.md comment verification conflicts with captured native indices; reconcile",
                &ctx.redactor(),
            ));
        }
        let comment=after.iter().find(|c|c.index==next&&c.body==body).ok_or_else(||uncertain("Backlog.md append acknowledgement has no uniquely verified native comment index",&ctx.redactor()))?;
        Ok(success(ctx, ResultData::Comment(comment.record(issue))))
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        config: &Configuration,
        issue: &IssueRef,
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let (skip, fingerprint) = pages::cursor(ctx, page)?;
        let task = self.get(ctx, config, issue).await?;
        let mut relations = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for id in &task.dependencies {
            if !ids.insert(id) {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            let mut other = issue.clone();
            other.native = NativeIssueId::Local { id: id.clone() };
            relations.push(Relationship {
                id: format!("dependencies:{id}"),
                issue: issue.clone(),
                kind: RelationshipKind::BlockedBy,
                other,
            });
        }
        if let Some(id) = &task.parent_task_id {
            let mut other = issue.clone();
            other.native = NativeIssueId::Local { id: id.clone() };
            relations.push(Relationship {
                id: format!("parentTaskId:{id}"),
                issue: issue.clone(),
                kind: RelationshipKind::ChildOf,
                other,
            });
        }
        Ok(success(
            ctx,
            ResultData::Relationships(pages::local_page(relations, page, skip, &fingerprint)),
        ))
    }
}
