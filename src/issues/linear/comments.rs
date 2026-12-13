use super::*;
const COMMENT: &str = "id body createdAt user { id name } issue { id identifier team { id } }";
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeComment {
    id: String,
    body: String,
    created_at: String,
    user: Option<Named>,
    issue: Option<NativeRef>,
}
impl LinearAdapter {
    fn comment(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        value: Value,
    ) -> NativeResult<Comment> {
        let row: NativeComment = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        if !uuid(&row.id) || row.created_at.trim().is_empty() {
            return Err(invalid(ctx));
        }
        let target = native_ref(ctx, row.issue.ok_or_else(|| invalid(ctx))?, true)?;
        if !matches!((&target.native,&issue.native),(NativeIssueId::Linear {id:a,..},NativeIssueId::Linear {id:b,..}) if a.eq_ignore_ascii_case(b))
        {
            return Err(invalid(ctx));
        }
        Ok(Comment {
            issue: target,
            id: Some(row.id),
            body: row.body,
            author: row.user.map(|u| u.entry(ctx)).transpose()?,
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
        let id = issue_id(ctx, issue)?;
        let cursor = after(ctx, request, None)?;
        let document = format!(
            "query AdmComments($id:String!,$first:Int!,$after:String) {{ issue(id:$id) {{ id identifier team {{ id }} comments(first:$first,after:$after) {{ nodes {{ {COMMENT} }} {PAGE} }} }} }}"
        );
        let data = self
            .graphql(
                ctx,
                document,
                json!({"id":id,"first":request.size,"after":cursor}),
                RequestRole::Read,
                None,
            )
            .await?;
        let row = data.get("issue").cloned().ok_or_else(|| invalid(ctx))?;
        let root = native_ref(
            ctx,
            serde_json::from_value(row.clone()).map_err(|_| invalid(ctx))?,
            true,
        )?;
        if !issue_id(ctx, &root)?.eq_ignore_ascii_case(id) {
            return Err(invalid(ctx));
        }
        let native: Connection<Value> =
            serde_json::from_value(row.get("comments").cloned().ok_or_else(|| invalid(ctx))?)
                .map_err(|_| invalid(ctx))?;
        let page = connection(ctx, native, request, None, false)?;
        let items = page
            .items
            .into_iter()
            .map(|v| self.comment(ctx, &root, v))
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
        let id = issue_id(ctx, issue)?;
        self.get(ctx, issue).await?;
        let document = format!(
            "mutation AdmComment($input:CommentCreateInput!) {{ commentCreate(input:$input) {{ success comment {{ {COMMENT} }} }} }}"
        );
        let data = self
            .graphql(
                ctx,
                document,
                json!({"input":{"issueId":id,"body":body}}),
                RequestRole::Mutation,
                Some("commentCreate"),
            )
            .await?;
        let value = data
            .get("commentCreate")
            .and_then(|p| p.get("comment"))
            .cloned()
            .ok_or_else(|| invalid(ctx))?;
        Ok(success(
            ctx,
            ResultData::Comment(self.comment(ctx, issue, value)?),
        ))
    }
}
