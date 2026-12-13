use super::*;
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    version: u32,
    connection_fingerprint: String,
    issue: IssueRef,
    other: IssueRef,
}
fn same(a: &IssueRef, b: &IssueRef) -> bool {
    a.connection == b.connection
        && a.scope == b.scope
        && matches!((&a.native,&b.native),(NativeIssueId::Number {number:a,api_id:ai},NativeIssueId::Number {number:b,api_id:bi}) if a==b&&(ai.is_none()||bi.is_none()||ai==bi))
}
fn relation(
    ctx: &TrackerContext<'_>,
    issue: IssueRef,
    other: IssueRef,
) -> NativeResult<Relationship> {
    let id = serde_json::to_string(&Key {
        version: 1,
        connection_fingerprint: ctx.prepared.connection_fingerprint.clone(),
        issue: issue.clone(),
        other: other.clone(),
    })
    .map_err(|_| invalid(ctx))?;
    Ok(Relationship {
        id,
        issue,
        kind: RelationshipKind::BlockedBy,
        other,
    })
}
impl GiteaAdapter {
    async fn dependencies(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        page: u32,
        size: u32,
    ) -> NativeResult<Vec<Value>> {
        let n = number(ctx, issue)?.to_string();
        let target = self.target(
            ctx,
            &["issues", &n, "dependencies"],
            &[
                ("page".into(), page.to_string()),
                ("limit".into(), size.to_string()),
            ],
        )?;
        let reply = match self.read(ctx, target).await {
            Err(IssueCallOutcome::Sanitized { result, .. })
                if result
                    .result()
                    .error
                    .as_ref()
                    .is_some_and(|e| e.kind == ErrorKind::NotFoundOrInaccessible) =>
            {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "Gitea native dependencies are disabled, missing, or inaccessible in this scope; the pre-read issue is not inferred absent",
                ));
            }
            other => other?,
        };
        let rows: Vec<Value> = serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
        if rows.len() > size as usize {
            return Err(invalid(ctx));
        }
        Ok(rows)
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let p = page_number(ctx, request, None)?;
        let root = self.get(ctx, issue).await?.reference;
        let rows = self.dependencies(ctx, &root, p, request.size).await?;
        let mut items = Vec::new();
        for row in rows {
            let other = self.record(ctx, row)?.reference;
            if same(&root, &other) {
                return Err(invalid(ctx));
            }
            items.push(relation(ctx, root.clone(), other)?);
        }
        // The pinned endpoint has real page/limit parameters but returns no Link,
        // total, or has-next flag. A native page-address probe is explicit and is NOT
        // a claim of More/exhaustion, nor an opaque provider cursor invented by ADM.
        let next = p
            .checked_add(1)
            .map(|p| continuation(ctx, p, None))
            .transpose()?;
        Ok(success(ctx,ResultData::Relationships(Page {items,continuation:next,completeness:Completeness::Incomplete {reason:"Gitea 1.24 dependency pages omit continuation/exhaustion metadata and can redact inaccessible blockers; explicit native next-page probing is not a promise of more or complete absence".into()}})))
    }
    pub(super) async fn relation_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        kind: RelationshipKind,
        other: &IssueRef,
    ) -> NativeResult<IssueCallOutcome> {
        if kind != RelationshipKind::BlockedBy {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "Gitea 1.24 dependency endpoints do not expose native ordinary related or parent-child writes; no comment/label emulation is supplied",
            ));
        }
        let n = number(ctx, issue)?.to_string();
        let b = number(ctx, other)?;
        let root = self.get(ctx, issue).await?.reference;
        let other = self.get(ctx, other).await?.reference;
        self.dependencies(ctx, &root, 1, 1).await?;
        let (owner, name) = repo(ctx)?;
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &["issues", &n, "dependencies"], &[])?,
                &serde_json::json!({"owner":owner,"repo":name,"index":b}),
                201,
            )
            .await?;
        let record = self.record(ctx, value)?;
        if record.reference != root {
            return Err(invalid(ctx));
        }
        Ok(success(
            ctx,
            ResultData::Relationship(relation(ctx, root, other)?),
        ))
    }
    pub(super) async fn relation_remove(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        id: &str,
    ) -> NativeResult<IssueCallOutcome> {
        let key: Key = crate::run_store::decode(id.as_bytes()).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid scoped Gitea dependency endpoint identity",
            )
        })?;
        if key.version != 1
            || key.connection_fingerprint != ctx.prepared.connection_fingerprint
            || !same(&key.issue, issue)
        {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "Gitea dependency identity leaves the frozen connection/anchor",
            ));
        }
        let n = number(ctx, issue)?.to_string();
        let b = number(ctx, &key.other)?;
        let root = self.get(ctx, issue).await?.reference;
        if !same(&root, &key.issue) {
            return Err(invalid(ctx));
        }
        let other = self.get(ctx, &key.other).await?.reference;
        if same(&root, &other) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid native Gitea self dependency",
            ));
        }
        self.dependencies(ctx, &root, 1, 1).await?;
        let (owner, name) = repo(ctx)?;
        // Actual release-1.24 RemoveIssueDependency returns StatusCreated (201),
        // despite its generated Swagger claiming 200. The pinned source is decisive.
        let value = self
            .write(
                ctx,
                HttpMethod::Delete,
                self.target(ctx, &["issues", &n, "dependencies"], &[])?,
                &serde_json::json!({"owner":owner,"repo":name,"index":b}),
                201,
            )
            .await?;
        let record = self.record(ctx, value)?;
        if record.reference != root {
            return Err(invalid(ctx));
        }
        Ok(success(
            ctx,
            ResultData::Acknowledgement {
                reference: Some(root),
            },
        ))
    }
}
