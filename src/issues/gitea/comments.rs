use super::*;
#[derive(Deserialize)]
struct Author {
    id: i64,
    login: String,
}
#[derive(Deserialize)]
struct NativeComment {
    id: u64,
    body: String,
    user: Option<Author>,
    issue_url: String,
    pull_request_url: String,
    created_at: String,
}
impl GiteaAdapter {
    fn comment(
        &self,
        ctx: &TrackerContext<'_>,
        root: &IssueRecord,
        value: Value,
    ) -> NativeResult<Comment> {
        let row: NativeComment = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        if row.id == 0
            || row.created_at.trim().is_empty()
            || !row.pull_request_url.is_empty()
            || root.provider_data.get("html_url").and_then(|v| v.as_str())
                != Some(row.issue_url.as_str())
        {
            return Err(invalid(ctx));
        }
        let author = if let Some(user) = row.user {
            if user.login.trim().is_empty() {
                return Err(invalid(ctx));
            }
            Some(MetadataEntry {
                id: user.id.to_string(),
                name: user.login,
            })
        } else {
            None
        };
        Ok(Comment {
            issue: root.reference.clone(),
            id: Some(row.id.to_string()),
            body: row.body,
            author,
            created_at: Some(row.created_at),
            system: false,
        })
    }
    pub(super) async fn comments_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let n = number(ctx, issue)?.to_string();
        let p = page_number(ctx, request, None)?;
        let root = self.get(ctx, issue).await?;
        let target = self.target(
            ctx,
            &["issues", &n, "comments"],
            &[
                ("limit".into(), request.size.to_string()),
                ("page".into(), p.to_string()),
            ],
        )?;
        let reply = self.read(ctx, target.clone()).await?;
        let page = self.page(ctx, reply, &target, request, None)?;
        let items = page
            .items
            .into_iter()
            .map(|row| self.comment(ctx, &root, row))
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
        let n = number(ctx, issue)?.to_string();
        let root = self.get(ctx, issue).await?;
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &["issues", &n, "comments"], &[])?,
                &serde_json::json!({"body":body}),
                201,
            )
            .await?;
        Ok(success(
            ctx,
            ResultData::Comment(self.comment(ctx, &root, value)?),
        ))
    }
}
