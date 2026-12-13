use super::*;
#[derive(Deserialize)]
struct Note {
    id: u64,
    body: String,
    author: Option<User>,
    created_at: String,
    system: bool,
    noteable_id: u64,
    noteable_iid: u64,
    noteable_type: String,
    project_id: u64,
}
impl GitlabAdapter {
    fn note(
        &self,
        ctx: &TrackerContext<'_>,
        project: &Project,
        issue: &IssueRef,
        value: Value,
    ) -> NativeResult<Comment> {
        let note: Note = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        let NativeIssueId::Number {
            number,
            api_id: Some(id),
        } = &issue.native
        else {
            return Err(invalid(ctx));
        };
        if note.id == 0
            || note.project_id != project.id
            || note.noteable_type != "Issue"
            || note.noteable_iid != *number
            || note.noteable_id.to_string() != *id
            || note.created_at.trim().is_empty()
        {
            return Err(invalid(ctx));
        }
        Ok(Comment {
            issue: issue.clone(),
            id: Some(note.id.to_string()),
            body: note.body,
            author: note.author.map(|a| a.entry(ctx)).transpose()?,
            created_at: Some(note.created_at),
            system: note.system,
        })
    }
    pub(super) async fn comments_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let iid = number(ctx, issue)?.to_string();
        let p = page_number(ctx, request, None)?;
        let project = self.project(ctx).await?;
        let root = self.get_in(ctx, &project, issue).await?.reference;
        let target = self.target(
            ctx,
            &project.id.to_string(),
            &["issues", &iid, "notes"],
            &[
                ("per_page".into(), request.size.to_string()),
                ("page".into(), p.to_string()),
                ("activity_filter".into(), "all_notes".into()),
            ],
        )?;
        let reply = self.read(ctx, target.clone()).await?;
        let page = self.page(ctx, reply, &target, request, None)?;
        let items = page
            .items
            .into_iter()
            .map(|v| self.note(ctx, &project, &root, v))
            .collect::<NativeResult<Vec<_>>>()?;
        Ok(success(
            ctx,
            ResultData::Comments(Page {
                items,
                continuation: page.continuation,
                completeness: page.completeness,
            }),
        ))
    }
    pub(super) async fn comment_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        body: &str,
    ) -> NativeResult<IssueCallOutcome> {
        if body.chars().count() > 1_000_000 {
            return Err(reject(
                ctx,
                ErrorKind::Limit,
                "GitLab note body exceeds its native character limit",
            ));
        }
        validate_literal_text(ctx, body)?;
        let iid = number(ctx, issue)?.to_string();
        let project = self.project(ctx).await?;
        let root = self.get_in(ctx, &project, issue).await?.reference;
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(
                    ctx,
                    &project.id.to_string(),
                    &["issues", &iid, "notes"],
                    &[],
                )?,
                &serde_json::json!({"body":body}),
                201,
            )
            .await?;
        let comment = self.note(ctx, &project, &root, value)?;
        if comment.system {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Comment(comment)))
    }
}
