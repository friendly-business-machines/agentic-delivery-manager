use super::*;
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
enum Phase {
    Dependencies { native_cursor: Option<Continuation> },
    Parent,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u32,
    phase: Phase,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    version: u32,
    connection_fingerprint: String,
    kind: RelationshipKind,
    issue: IssueRef,
    other: IssueRef,
}
fn api_id(ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<u64> {
    if let NativeIssueId::Number {
        api_id: Some(id), ..
    } = &issue.native
    {
        id.parse().map_err(|_| invalid(ctx))
    } else {
        Err(invalid(ctx))
    }
}
fn edge(
    ctx: &TrackerContext<'_>,
    issue: IssueRef,
    kind: RelationshipKind,
    other: IssueRef,
) -> NativeResult<Relationship> {
    let id = serde_json::to_string(&Edge {
        version: 1,
        connection_fingerprint: ctx.prepared.connection_fingerprint.clone(),
        kind,
        issue: issue.clone(),
        other: other.clone(),
    })
    .map_err(|_| invalid(ctx))?;
    Ok(Relationship {
        id,
        issue,
        kind,
        other,
    })
}
fn next(ctx: &TrackerContext<'_>, phase: Phase) -> NativeResult<Continuation> {
    Ok(Continuation {
        opaque: serde_json::to_string(&Cursor { version: 1, phase }).map_err(|_| invalid(ctx))?,
        query_fingerprint: fingerprint(ctx, None)?,
    })
}
fn phase(ctx: &TrackerContext<'_>, page: &PageRequest) -> NativeResult<Phase> {
    if let Some(cursor) = &page.continuation {
        if cursor.query_fingerprint != fingerprint(ctx, None)? {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "GitHub relationship cursor belongs to a different frozen query",
            ));
        }
        let cursor: Cursor = crate::run_store::decode(cursor.opaque.as_bytes()).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid GitHub relationship cursor",
            )
        })?;
        if cursor.version != 1 {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "unsupported GitHub relationship cursor",
            ));
        }
        Ok(cursor.phase)
    } else {
        Ok(Phase::Dependencies {
            native_cursor: None,
        })
    }
}
impl GithubAdapter {
    // A successful bounded GET is endpoint evidence, not write permission or a
    // repository-wide feature guarantee. No 404 inference or alternative write.
    async fn feature(&self, ctx: &TrackerContext<'_>, target: HttpTarget) -> NativeResult<()> {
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
                    "GitHub optional relationship endpoint is missing or inaccessible in this scope; basic issue availability was already checked, and global feature absence is not inferred",
                ));
            }
            other => other?,
        };
        let rows = reply.data.as_array().ok_or_else(|| invalid(ctx))?;
        if rows.len() > 1 {
            return Err(invalid(ctx));
        }
        for row in rows {
            let native: NativeIssue =
                serde_json::from_value(row.clone()).map_err(|_| invalid(ctx))?;
            if native.id == 0 || native.number == 0 {
                return Err(invalid(ctx));
            }
        }
        Ok(())
    }
    fn related_record(
        &self,
        ctx: &TrackerContext<'_>,
        value: serde_json::Value,
    ) -> NativeResult<IssueRecord> {
        if value
            .get("repository_url")
            .and_then(|v| v.as_str())
            .is_some_and(|url| !self.url_matches(ctx, url, &[]))
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub cross-repository relationships are not requalified as issues in the frozen named repository",
            ));
        }
        self.record(ctx, value)
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        page: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let phase = phase(ctx, page)?;
        let n = number(ctx, issue)?.to_string();
        let root = self.get(ctx, issue).await?;
        match phase {
            Phase::Dependencies { native_cursor } => {
                let request = PageRequest {
                    size: page.size,
                    continuation: native_cursor,
                };
                let p = page_number(ctx, &request, None)?;
                let target = self.target(
                    ctx,
                    &["issues", &n, "dependencies", "blocked_by"],
                    &[
                        ("per_page".into(), page.size.to_string()),
                        ("page".into(), p.to_string()),
                    ],
                )?;
                let reply = self.read(ctx, target.clone()).await?;
                let rows: Vec<serde_json::Value> =
                    serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
                if rows.len() > page.size as usize {
                    return Err(invalid(ctx));
                }
                let mut items = Vec::new();
                for row in rows {
                    let other = self.related_record(ctx, row)?.reference;
                    if other == root.reference {
                        return Err(invalid(ctx));
                    }
                    items.push(edge(
                        ctx,
                        root.reference.clone(),
                        RelationshipKind::BlockedBy,
                        other,
                    )?);
                }
                let native_cursor =
                    link_page(ctx, self.client.scope(), &target, &reply.response, None)?;
                let phase = if native_cursor.is_some() {
                    Phase::Dependencies { native_cursor }
                } else {
                    Phase::Parent
                };
                Ok(success(
                    ctx,
                    ResultData::Relationships(Page {
                        items,
                        continuation: Some(next(ctx, phase)?),
                        completeness: Completeness::More,
                    }),
                ))
            }
            Phase::Parent => {
                let reply = self
                    .read(ctx, self.target(ctx, &["issues", &n, "parent"], &[])?)
                    .await?;
                let parent = self.related_record(ctx, reply.data)?.reference;
                if parent == root.reference {
                    return Err(invalid(ctx));
                }
                Ok(success(
                    ctx,
                    ResultData::Relationships(Page {
                        items: vec![edge(
                            ctx,
                            root.reference,
                            RelationshipKind::ChildOf,
                            parent,
                        )?],
                        continuation: None,
                        completeness: Completeness::Complete,
                    }),
                ))
            }
        }
    }
    pub(super) async fn relation_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        kind: RelationshipKind,
        other: &IssueRef,
    ) -> NativeResult<IssueCallOutcome> {
        if kind == RelationshipKind::Related {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitHub has no supported native ordinary-related endpoint; comments/labels are not substituted",
            ));
        }
        let a = number(ctx, issue)?.to_string();
        let b = number(ctx, other)?.to_string();
        let root = self.get(ctx, issue).await?.reference;
        let other = self.get(ctx, other).await?.reference;
        let tail = if kind == RelationshipKind::BlockedBy {
            vec!["issues", a.as_str(), "dependencies", "blocked_by"]
        } else {
            vec!["issues", b.as_str(), "sub_issues"]
        };
        self.feature(
            ctx,
            self.target(
                ctx,
                &tail,
                &[("per_page".into(), "1".into()), ("page".into(), "1".into())],
            )?,
        )
        .await?;
        let body = if kind == RelationshipKind::BlockedBy {
            serde_json::json!({"issue_id":api_id(ctx,&other)?})
        } else {
            serde_json::json!({"sub_issue_id":api_id(ctx,&root)?,"replace_parent":false})
        };
        let value = self
            .write(
                ctx,
                HttpMethod::Post,
                self.target(ctx, &tail, &[])?,
                &body,
                201,
            )
            .await?;
        self.edge_ack(ctx, value, &root, &other)?;
        Ok(success(
            ctx,
            ResultData::Relationship(edge(ctx, root, kind, other)?),
        ))
    }
    // Dedicated endpoint + expected native status is the action acknowledgement;
    // its native issue body must identify an explicit captured endpoint. It is not
    // an invented edge object or a later matching-fields execution proof.
    fn edge_ack(
        &self,
        ctx: &TrackerContext<'_>,
        value: serde_json::Value,
        root: &IssueRef,
        other: &IssueRef,
    ) -> NativeResult<()> {
        let record = self.record(ctx, value)?;
        if &record.reference != root && &record.reference != other {
            return Err(invalid(ctx));
        }
        Ok(())
    }
    pub(super) async fn relation_remove(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        relation_id: &str,
    ) -> NativeResult<IssueCallOutcome> {
        let key: Edge = crate::run_store::decode(relation_id.as_bytes()).map_err(|_| {
            reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid scoped GitHub native endpoint key",
            )
        })?;
        let a = number(ctx, issue)?.to_string();
        if key.version != 1
            || key.connection_fingerprint != ctx.prepared.connection_fingerprint
            || number(ctx, &key.issue)?.to_string() != a
            || key.kind == RelationshipKind::Related
        {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "GitHub native endpoint key leaves the frozen scope or relationship kind",
            ));
        }
        let b = number(ctx, &key.other)?.to_string();
        let root = self.get(ctx, issue).await?.reference;
        if root != key.issue {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "GitHub native edge anchor identity does not match the captured request",
            ));
        }
        let other = self.get(ctx, &key.other).await?.reference;
        if root == other {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "invalid native self-edge key",
            ));
        }
        let feature = if key.kind == RelationshipKind::BlockedBy {
            vec!["issues", a.as_str(), "dependencies", "blocked_by"]
        } else {
            vec!["issues", b.as_str(), "sub_issues"]
        };
        self.feature(
            ctx,
            self.target(
                ctx,
                &feature,
                &[("per_page".into(), "1".into()), ("page".into(), "1".into())],
            )?,
        )
        .await?;
        let other_id = api_id(ctx, &other)?.to_string();
        let tail = if key.kind == RelationshipKind::BlockedBy {
            vec![
                "issues",
                a.as_str(),
                "dependencies",
                "blocked_by",
                other_id.as_str(),
            ]
        } else {
            vec!["issues", b.as_str(), "sub_issue"]
        };
        let body = if key.kind == RelationshipKind::BlockedBy {
            serde_json::Value::Null
        } else {
            serde_json::json!({"sub_issue_id":api_id(ctx,&root)?})
        };
        let value = self
            .write(
                ctx,
                HttpMethod::Delete,
                self.target(ctx, &tail, &[])?,
                &body,
                200,
            )
            .await?;
        self.edge_ack(ctx, value, &root, &other)?;
        Ok(success(
            ctx,
            ResultData::Acknowledgement {
                reference: Some(root),
            },
        ))
    }
}
