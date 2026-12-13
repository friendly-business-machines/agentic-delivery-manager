use super::*;
#[derive(Deserialize)]
struct Detail {
    id: u64,
    source_issue: Value,
    target_issue: Value,
    link_type: String,
}
fn positive(ctx: &TrackerContext<'_>, id: &str) -> NativeResult<u64> {
    id.parse::<u64>().ok().filter(|id| *id > 0).ok_or_else(|| {
        reject(
            ctx,
            ErrorKind::InvalidInput,
            "GitLab native issue-link IDs are positive integers, not issue IIDs",
        )
    })
}
impl GitlabAdapter {
    async fn optional_read(
        &self,
        ctx: &TrackerContext<'_>,
        target: HttpTarget,
    ) -> NativeResult<JsonReply> {
        match self.read(ctx, target).await {
            Err(IssueCallOutcome::Sanitized { result, .. })
                if result
                    .result()
                    .error
                    .as_ref()
                    .is_some_and(|e| e.kind == ErrorKind::NotFoundOrInaccessible) =>
            {
                Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "GitLab optional link/metadata endpoint is missing or inaccessible in this configured scope; global feature or basic issue absence was not inferred",
                ))
            }
            other => other,
        }
    }
    async fn link_version(&self, ctx: &TrackerContext<'_>) -> NativeResult<()> {
        let target = self
            .client
            .scope()
            .endpoint(&["metadata"], &[])
            .map_err(|_| invalid(ctx))?;
        let reply = self.optional_read(ctx, target).await?;
        let version = reply
            .data
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid(ctx))?;
        let core = version.split(['-', '+']).next().unwrap_or("");
        let pieces: Vec<_> = core.split('.').collect();
        if pieces.len() != 3 {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab link acknowledgement version cannot be established",
            ));
        }
        let major = pieces[0].parse::<u32>().map_err(|_| invalid(ctx))?;
        let minor = pieces[1].parse::<u32>().map_err(|_| invalid(ctx))?;
        pieces[2].parse::<u32>().map_err(|_| invalid(ctx))?;
        if major < 18 || major == 18 && minor < 9 {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab link writes require the documented 18.9+ native link-ID acknowledgements; basic issue operations remain usable",
            ));
        }
        Ok(())
    }
    async fn link_probe(
        &self,
        ctx: &TrackerContext<'_>,
        project: &Project,
        iid: &str,
    ) -> NativeResult<()> {
        let reply = self
            .optional_read(
                ctx,
                self.target(ctx, &project.id.to_string(), &["issues", iid, "links"], &[])?,
            )
            .await?;
        if !reply.data.is_array() {
            return Err(invalid(ctx));
        }
        Ok(())
    }
    fn link_detail(
        &self,
        ctx: &TrackerContext<'_>,
        project: &Project,
        anchor: &IssueRef,
        value: Value,
    ) -> NativeResult<Relationship> {
        let detail: Detail = serde_json::from_value(value).map_err(|_| invalid(ctx))?;
        if detail.id == 0 {
            return Err(invalid(ctx));
        }
        for row in [&detail.source_issue, &detail.target_issue] {
            if row.get("project_id").and_then(|v| v.as_u64()) != Some(project.id) {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "cross-project GitLab links are not requalified into the frozen named project",
                ));
            }
        }
        let source = self.record(ctx, project, detail.source_issue)?.reference;
        let target = self.record(ctx, project, detail.target_issue)?.reference;
        if source == target || (&source != anchor && &target != anchor) {
            return Err(invalid(ctx));
        }
        Ok(match detail.link_type.as_str() {
            "relates_to" => Relationship {
                id: detail.id.to_string(),
                issue: anchor.clone(),
                kind: RelationshipKind::Related,
                other: if &source == anchor { target } else { source },
            },
            "blocks" => Relationship {
                id: detail.id.to_string(),
                issue: target,
                kind: RelationshipKind::BlockedBy,
                other: source,
            },
            "is_blocked_by" => Relationship {
                id: detail.id.to_string(),
                issue: source,
                kind: RelationshipKind::BlockedBy,
                other: target,
            },
            _ => {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "unknown GitLab native link type is not reclassified",
                ));
            }
        })
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let iid = number(ctx, issue)?.to_string();
        page_number(ctx, request, None)?;
        let project = self.project(ctx).await?;
        let root = self.get_in(ctx, &project, issue).await?.reference;
        let reply = self
            .optional_read(
                ctx,
                self.target(
                    ctx,
                    &project.id.to_string(),
                    &["issues", &iid, "links"],
                    &[],
                )?,
            )
            .await?;
        // Pinned Ruby API includes PaginationParams but PRESENTS this whole native
        // array without paginate(). Do not invent server cursors from that inclusion.
        if reply.response.headers().any(|(k, v)| {
            k.eq_ignore_ascii_case("link") || k.eq_ignore_ascii_case("x-next-page") && !v.is_empty()
        }) {
            return Err(reject(
                ctx,
                ErrorKind::Protocol,
                "GitLab native link pagination differs from the pinned unpaginated API; exhaustion was not inferred",
            ));
        }
        let rows: Vec<Value> = serde_json::from_value(reply.data).map_err(|_| invalid(ctx))?;
        let page = local_window(ctx, rows, request, None)?;
        let mut items = Vec::new();
        for row in page.items {
            let id = row
                .get("issue_link_id")
                .and_then(|v| v.as_u64())
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid(ctx))?;
            let kind = row
                .get("link_type")
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid(ctx))?
                .to_owned();
            if row.get("project_id").and_then(|v| v.as_u64()) != Some(project.id) {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "cross-project GitLab link is outside this named project scope",
                ));
            }
            let other = self.record(ctx, &project, row)?.reference;
            items.push(match kind.as_str() {
                "relates_to" => Relationship {
                    id: id.to_string(),
                    issue: root.clone(),
                    kind: RelationshipKind::Related,
                    other,
                },
                "is_blocked_by" => Relationship {
                    id: id.to_string(),
                    issue: root.clone(),
                    kind: RelationshipKind::BlockedBy,
                    other,
                },
                "blocks" => Relationship {
                    id: id.to_string(),
                    issue: other,
                    kind: RelationshipKind::BlockedBy,
                    other: root.clone(),
                },
                _ => {
                    return Err(reject(
                        ctx,
                        ErrorKind::Unsupported,
                        "unknown GitLab link type is not reclassified",
                    ));
                }
            });
        }
        Ok(success(
            ctx,
            ResultData::Relationships(Page {
                items,
                continuation: page.continuation,
                completeness: page.completeness,
            }),
        ))
    }
    pub(super) async fn relation_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        kind: RelationshipKind,
        other: &IssueRef,
    ) -> NativeResult<IssueCallOutcome> {
        if kind == RelationshipKind::ChildOf {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "GitLab REST issue links are not parent-child/epic/work-item hierarchy",
            ));
        }
        let iid = number(ctx, issue)?.to_string();
        let other_iid = number(ctx, other)?;
        let project = self.project(ctx).await?;
        let root = self.get_in(ctx, &project, issue).await?.reference;
        let other = self.get_in(ctx, &project, other).await?.reference;
        self.link_version(ctx).await?;
        self.link_probe(ctx, &project, &iid).await?;
        let value=self.write(ctx,HttpMethod::Post,self.target(ctx,&project.id.to_string(),&["issues",&iid,"links"],&[])?,&serde_json::json!({"target_project_id":project.id,"target_issue_iid":other_iid,"link_type":if kind==RelationshipKind::BlockedBy{"is_blocked_by"}else{"relates_to"}}),201).await?;
        let relation = self.link_detail(ctx, &project, &root, value)?;
        if relation.kind != kind || relation.issue != root || relation.other != other {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Relationship(relation)))
    }
    pub(super) async fn relation_remove(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        id: &str,
    ) -> NativeResult<IssueCallOutcome> {
        let link_id = positive(ctx, id)?;
        let iid = number(ctx, issue)?.to_string();
        let project = self.project(ctx).await?;
        let root = self.get_in(ctx, &project, issue).await?.reference;
        self.link_version(ctx).await?;
        let target = self.target(
            ctx,
            &project.id.to_string(),
            &["issues", &iid, "links", &link_id.to_string()],
            &[],
        )?;
        let before = self.optional_read(ctx, target.clone()).await?;
        let before = self.link_detail(ctx, &project, &root, before.data)?;
        if before.id != link_id.to_string() {
            return Err(invalid(ctx));
        }
        let value = self
            .write(ctx, HttpMethod::Delete, target, &Value::Null, 200)
            .await?;
        let after = self.link_detail(ctx, &project, &root, value)?;
        if after != before {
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
