use super::*;
use crate::runner::issue_records::issue_digest;
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u32,
    offset: usize,
}
fn window(ctx: &TrackerContext<'_>, page: &PageRequest) -> NativeResult<(usize, String)> {
    let mut action = ctx.prepared.request.action.clone();
    match &mut action {
        IssueAction::CommentsList { page, .. } | IssueAction::RelationsList { page, .. } => {
            page.continuation = None
        }
        _ => return Err(input(ctx, "operation has no Beads collection window")),
    }
    let fingerprint = issue_digest(&(&ctx.prepared.connection_fingerprint, action))
        .map_err(|_| input(ctx, "cannot bind Beads collection cursor"))?;
    let offset = if let Some(token) = &page.continuation {
        if token.query_fingerprint != fingerprint {
            return Err(input(
                ctx,
                "Beads cursor belongs to a different native query",
            ));
        }
        let cursor: Cursor = crate::run_store::decode(token.opaque.as_bytes())
            .map_err(|_| input(ctx, "invalid Beads collection cursor"))?;
        if cursor.version != 1 {
            return Err(input(ctx, "unsupported Beads collection cursor"));
        }
        cursor.offset
    } else {
        0
    };
    Ok((offset, fingerprint))
}
fn page<T>(items: Vec<T>, request: &PageRequest, offset: usize, fingerprint: String) -> Page<T> {
    let end = offset.saturating_add(request.size as usize);
    let next = (end < items.len()).then(|| Continuation {
        opaque: serde_json::to_string(&Cursor {
            version: 1,
            offset: end,
        })
        .unwrap(),
        query_fingerprint: fingerprint,
    });
    Page {
        items: items
            .into_iter()
            .skip(offset)
            .take(request.size as usize)
            .collect(),
        completeness: if next.is_some() {
            Completeness::More
        } else {
            Completeness::Complete
        },
        continuation: next,
    }
}
#[derive(Deserialize)]
struct NativeComment {
    id: String,
    issue_id: String,
    author: String,
    text: String,
    created_at: String,
}
impl NativeComment {
    fn record(self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<Comment> {
        if self.issue_id != local_id(ctx, issue)?
            || self.id.trim().is_empty()
            || self.text.trim().is_empty()
            || self.created_at.trim().is_empty()
        {
            return Err(invalid_response(read_context(ctx), &ctx.redactor()));
        }
        Ok(Comment {
            issue: issue.clone(),
            id: Some(self.id),
            body: self.text,
            author: (!self.author.is_empty()).then(|| MetadataEntry {
                id: self.author.clone(),
                name: self.author,
            }),
            created_at: Some(self.created_at),
            system: false,
        })
    }
}
#[derive(Deserialize)]
struct NativeEdge {
    #[serde(default)]
    id: Option<String>,
    issue_id: String,
    depends_on_id: String,
    #[serde(rename = "type")]
    kind: String,
}
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgeKey {
    version: u32,
    connection_fingerprint: String,
    issue_id: String,
    depends_on_id: String,
    native_id: Option<String>,
}
fn native_kind(kind: RelationshipKind) -> &'static str {
    match kind {
        RelationshipKind::BlockedBy => "blocks",
        RelationshipKind::Related => "related",
        RelationshipKind::ChildOf => "parent-child",
    }
}
impl NativeEdge {
    fn record(&self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<Relationship> {
        if self.issue_id != local_id(ctx, issue)? || !valid_id(&self.depends_on_id) {
            return Err(unsupported(
                ctx,
                "Beads external or differently scoped dependency endpoints are not representable by this local connection",
            ));
        }
        let kind = match self.kind.as_str() {
            "blocks" => RelationshipKind::BlockedBy,
            "related" => RelationshipKind::Related,
            "parent-child" => RelationshipKind::ChildOf,
            _ => {
                return Err(unsupported(
                    ctx,
                    "Beads has native dependency kinds outside this contract; no edge was silently reclassified or omitted",
                ));
            }
        };
        let id = serde_json::to_string(&EdgeKey {
            version: 1,
            connection_fingerprint: ctx.prepared.connection_fingerprint.clone(),
            issue_id: self.issue_id.clone(),
            depends_on_id: self.depends_on_id.clone(),
            native_id: self.id.clone(),
        })
        .unwrap();
        let mut other = issue.clone();
        other.native = NativeIssueId::Local {
            id: self.depends_on_id.clone(),
        };
        Ok(Relationship {
            id,
            issue: issue.clone(),
            kind,
            other,
        })
    }
}
impl BeadsAdapter {
    pub(super) async fn comments_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let (offset, fingerprint) = window(ctx, request)?;
        self.get(ctx, issue).await?;
        let data = self
            .json(
                ctx,
                NativeArgs::beads_v1()
                    .word("comments")
                    .unwrap()
                    .positional(local_id(ctx, issue)?)
                    .unwrap(),
            )
            .await?;
        let comments: Vec<NativeComment> = serde_json::from_value(data)
            .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let mut ids = std::collections::BTreeSet::new();
        let mut records = Vec::new();
        for comment in comments {
            if !ids.insert(comment.id.clone()) {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
            records.push(comment.record(ctx, issue)?);
        }
        Ok(success(
            ctx,
            ResultData::Comments(page(records, request, offset, fingerprint)),
        ))
    }
    pub(super) async fn comment_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        body: &str,
    ) -> NativeResult<IssueCallOutcome> {
        if body == "-" {
            return Err(unsupported(
                ctx,
                "a native stdin sentinel is not substituted for a literal Beads comment",
            ));
        }
        let args = NativeArgs::beads_v1()
            .word("comments")
            .unwrap()
            .word("add")
            .unwrap()
            .positional(local_id(ctx, issue)?)
            .unwrap()
            .end_value(body)
            .map_err(|e| process_error(ctx, e))?;
        self.get(ctx, issue).await?;
        let data = self.mutation_json(ctx, args).await?;
        let comment: NativeComment = serde_json::from_value(data).map_err(|_| {
            uncertain(
                "Beads append acknowledgement lacks the native comment identity",
                &ctx.redactor(),
            )
        })?;
        let comment = comment.record(ctx, issue)?;
        Ok(success(ctx, ResultData::Comment(comment)))
    }
    async fn edges(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
    ) -> NativeResult<Vec<NativeEdge>> {
        let id = local_id(ctx, issue)?;
        // Source v1.4.0 chooses raw edge records by the TYPED anchor count; its
        // batch reader deduplicates identical anchors. This avoids the single-id
        // neighbor view that silently drops dangling/external dependency edges.
        let args = NativeArgs::beads_v1()
            .word("dep")
            .unwrap()
            .word("list")
            .unwrap()
            .positional(id)
            .unwrap()
            .positional(id)
            .unwrap()
            .option_value("--direction", "down")
            .unwrap();
        let data = self.json(ctx, args).await?;
        let edges: Vec<NativeEdge> = serde_json::from_value(data)
            .map_err(|_| invalid_response(read_context(ctx), &ctx.redactor()))?;
        let mut targets = std::collections::BTreeSet::new();
        for edge in &edges {
            edge.record(ctx, issue)?;
            if !targets.insert(&edge.depends_on_id) {
                return Err(invalid_response(read_context(ctx), &ctx.redactor()));
            }
        }
        Ok(edges)
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let (offset, fingerprint) = window(ctx, request)?;
        self.get(ctx, issue).await?;
        let edges = self.edges(ctx, issue).await?;
        let records = edges
            .into_iter()
            .map(|edge| edge.record(ctx, issue))
            .collect::<NativeResult<Vec<_>>>()?;
        Ok(success(
            ctx,
            ResultData::Relationships(page(records, request, offset, fingerprint)),
        ))
    }
    pub(super) async fn relation_add(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        kind: RelationshipKind,
        other: &IssueRef,
    ) -> NativeResult<IssueCallOutcome> {
        let id = local_id(ctx, issue)?;
        let other_id = local_id(ctx, other)?;
        self.get(ctx, issue).await?;
        self.get(ctx, other).await?;
        let existing = self.edges(ctx, issue).await?;
        if existing
            .iter()
            .any(|e| e.depends_on_id == other_id && e.kind != native_kind(kind))
        {
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::Conflict,
                None,
                "Beads dependency endpoint already has another native type; it was not replaced"
                    .into(),
                false,
                &ctx.redactor(),
            ));
        }
        let args = NativeArgs::beads_v1()
            .word("dep")
            .unwrap()
            .word("add")
            .unwrap()
            .positional(id)
            .unwrap()
            .positional(other_id)
            .unwrap()
            .option_value("--type", native_kind(kind))
            .unwrap();
        let data = self.mutation_json(ctx, args).await?;
        if data.get("issue_id").and_then(|v| v.as_str()) != Some(id)
            || data.get("depends_on_id").and_then(|v| v.as_str()) != Some(other_id)
            || data.get("type").and_then(|v| v.as_str()) != Some(native_kind(kind))
            || data.get("status").and_then(|v| v.as_str()) != Some("added")
        {
            return Err(uncertain(
                "Beads dependency acknowledgement does not attribute the requested native edge",
                &ctx.redactor(),
            ));
        }
        let relation = NativeEdge {
            id: None,
            issue_id: id.into(),
            depends_on_id: other_id.into(),
            kind: native_kind(kind).into(),
        }
        .record(ctx, issue)?;
        Ok(success(ctx, ResultData::Relationship(relation)))
    }
    pub(super) async fn relation_remove(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        relation_id: &str,
    ) -> NativeResult<IssueCallOutcome> {
        let id = local_id(ctx, issue)?;
        let key: EdgeKey = crate::run_store::decode(relation_id.as_bytes())
            .map_err(|_| input(ctx, "invalid Beads native edge identity"))?;
        if key.version != 1
            || key.connection_fingerprint != ctx.prepared.connection_fingerprint
            || key.issue_id != id
            || !valid_id(&key.depends_on_id)
        {
            return Err(input(
                ctx,
                "Beads edge identity belongs to a different frozen connection or native anchor",
            ));
        }
        self.get(ctx, issue).await?;
        let edges = self.edges(ctx, issue).await?;
        let Some(edge) = edges.iter().find(|e| e.depends_on_id == key.depends_on_id) else {
            return Err(failure(
                ctx.prepared.request.action.operation(),
                ErrorKind::NotFoundOrInaccessible,
                None,
                "native Beads edge is missing or inaccessible".into(),
                true,
                &ctx.redactor(),
            ));
        };
        if key
            .native_id
            .as_ref()
            .is_some_and(|native| Some(native) != edge.id.as_ref())
        {
            return Err(input(
                ctx,
                "Beads edge surrogate identity no longer matches its native endpoints",
            ));
        }
        let args = NativeArgs::beads_v1()
            .word("dep")
            .unwrap()
            .word("remove")
            .unwrap()
            .positional(id)
            .unwrap()
            .positional(&key.depends_on_id)
            .unwrap();
        let data = self.mutation_json(ctx, args).await?;
        if data.get("issue_id").and_then(|v| v.as_str()) != Some(id)
            || data.get("depends_on_id").and_then(|v| v.as_str())
                != Some(key.depends_on_id.as_str())
            || data.get("removed").and_then(|v| v.as_bool()) != Some(true)
        {
            return Err(uncertain(
                "Beads removal has no attributable native removed acknowledgement",
                &ctx.redactor(),
            ));
        }
        Ok(success(
            ctx,
            ResultData::Acknowledgement {
                reference: Some(issue.clone()),
            },
        ))
    }
}
