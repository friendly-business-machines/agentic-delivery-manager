use super::*;
#[derive(Deserialize)]
struct NativeComment {
    id: u64,
    issue_url: String,
    body: String,
    user: Option<User>,
    created_at: String,
}
impl GithubAdapter {
    fn comment(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        value: serde_json::Value,
    ) -> NativeResult<Comment> {
        let native: NativeComment = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        let n = number(ctx, issue)?;
        if native.id == 0
            || native.created_at.trim().is_empty()
            || !self.url_matches(ctx, &native.issue_url, &["issues", &n.to_string()])
        {
            return Err(invalid(ctx));
        }
        Ok(Comment {
            id: Some(native.id.to_string()),
            issue: issue.clone(),
            body: native.body,
            author: native.user.map(|u| u.entry(ctx)).transpose()?,
            created_at: Some(native.created_at),
            system: false,
        })
    }
    pub(super) async fn comments_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let n = number(ctx, issue)?;
        let p = page_number(ctx, page, None)?;
        let target = self.target(
            ctx,
            &["issues", &n.to_string(), "comments"],
            &[
                ("per_page".into(), page.size.to_string()),
                ("page".into(), p.to_string()),
            ],
        )?;
        let root = self.get(ctx, issue).await?;
        let reply = self.read(ctx, target.clone()).await?;
        let values: Vec<serde_json::Value> =
            serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
        if values.len() > page.size as usize {
            return Err(invalid(ctx));
        }
        let items = values
            .into_iter()
            .map(|v| self.comment(ctx, &root.reference, v))
            .collect::<NativeResult<Vec<_>>>()?;
        let continuation = link_page(ctx, self.client.scope(), &target, &reply.response, None)?;
        Ok(success(
            ctx,
            ResultData::Comments(Page {
                items,
                completeness: if continuation.is_some() {
                    Completeness::More
                } else {
                    Completeness::Complete
                },
                continuation,
            }),
        ))
    }
    pub(super) async fn comment_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        body: &str,
    ) -> NativeResult<IssueCallOutcome> {
        let n = number(ctx, issue)?;
        let root = self.get(ctx, issue).await?;
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &["issues", &n.to_string(), "comments"], &[])?,
                &serde_json::json!({"body":body}),
                201,
            )
            .await?;
        let comment = self.comment(ctx, &root.reference, value)?;
        Ok(success(ctx, ResultData::Comment(comment)))
    }
}
