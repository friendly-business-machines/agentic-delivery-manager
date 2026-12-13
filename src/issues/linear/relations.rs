use super::*;
const REF: &str = "id identifier team { id }";
const REL: &str =
    "id type issue { id identifier team { id } } relatedIssue { id identifier team { id } }";
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeRelation {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    issue: NativeRef,
    related_issue: NativeRef,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    #[serde(flatten)]
    root: NativeRef,
    relations: Connection<NativeRelation>,
    inverse_relations: Connection<NativeRelation>,
    parent: Option<NativeRef>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParentKey {
    version: u32,
    connection_fingerprint: String,
    issue: IssueRef,
    parent: IssueRef,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Inverse,
    Outgoing,
    Parent,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u32,
    direction: Direction,
    native_cursor: Option<Continuation>,
}
fn same(a: &IssueRef, b: &IssueRef) -> bool {
    a.connection == b.connection
        && a.scope == b.scope
        && matches!((&a.native,&b.native),(NativeIssueId::Linear {id:a,..},NativeIssueId::Linear {id:b,..}) if a.eq_ignore_ascii_case(b))
}
fn parent_edge(
    ctx: &TrackerContext<'_>,
    issue: IssueRef,
    parent: IssueRef,
) -> NativeResult<Relationship> {
    let id = serde_json::to_string(&ParentKey {
        version: 1,
        connection_fingerprint: ctx.prepared.connection_fingerprint.clone(),
        issue: issue.clone(),
        parent: parent.clone(),
    })
    .map_err(|_| invalid(ctx))?;
    Ok(Relationship {
        id,
        issue,
        kind: RelationshipKind::ChildOf,
        other: parent,
    })
}
fn next(
    ctx: &TrackerContext<'_>,
    direction: Direction,
    native_cursor: Option<Continuation>,
) -> NativeResult<Continuation> {
    Ok(Continuation {
        opaque: serde_json::to_string(&Cursor {
            version: 1,
            direction,
            native_cursor,
        })
        .map_err(|_| invalid(ctx))?,
        query_fingerprint: fingerprint(ctx, None)?,
    })
}
impl LinearAdapter {
    fn relation(
        &self,
        ctx: &TrackerContext<'_>,
        row: NativeRelation,
        anchor: &IssueRef,
    ) -> NativeResult<Relationship> {
        if !uuid(&row.id) {
            return Err(invalid(ctx));
        }
        if !matches!(row.kind.as_str(), "blocks" | "related") {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "Linear duplicate/merge, deprecated similar, or unknown relations are not ordinary related links",
            ));
        }
        let source = native_ref(ctx, row.issue, true)?;
        let target = native_ref(ctx, row.related_issue, true)?;
        if same(&source, &target) || !same(&source, anchor) && !same(&target, anchor) {
            return Err(invalid(ctx));
        }
        Ok(if row.kind == "blocks" {
            Relationship {
                id: row.id,
                issue: target,
                kind: RelationshipKind::BlockedBy,
                other: source,
            }
        } else {
            Relationship {
                id: row.id,
                issue: anchor.clone(),
                kind: RelationshipKind::Related,
                other: if same(&source, anchor) {
                    target
                } else {
                    source
                },
            }
        })
    }
    async fn snapshot(&self, ctx: &TrackerContext<'_>, issue: &IssueRef) -> NativeResult<Snapshot> {
        let id = issue_id(ctx, issue)?;
        let document = format!(
            "query AdmLinks($id:String!) {{ issue(id:$id) {{ {REF} parent {{ {REF} }} relations(first:100) {{ nodes {{ {REL} }} {PAGE} }} inverseRelations(first:100) {{ nodes {{ {REL} }} {PAGE} }} }} }}"
        );
        let data = self
            .graphql(ctx, document, json!({"id":id}), RequestRole::Read, None)
            .await?;
        let snapshot: Snapshot =
            serde_json::from_value(data.get("issue").cloned().ok_or_else(|| invalid(ctx))?)
                .map_err(|_| invalid(ctx))?;
        let root = native_ref(ctx, snapshot.root.clone(), true)?;
        if !same(&root, issue)
            || snapshot.relations.nodes.len() > 100
            || snapshot.inverse_relations.nodes.len() > 100
        {
            return Err(invalid(ctx));
        }
        Ok(snapshot)
    }
    pub(super) async fn relations_list(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        request: &PageRequest,
    ) -> NativeResult<IssueCallOutcome> {
        let cursor = if let Some(cursor) = &request.continuation {
            if cursor.query_fingerprint != fingerprint(ctx, None)? {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "Linear relation cursor belongs to a different frozen query",
                ));
            }
            let cursor: Cursor =
                crate::run_store::decode(cursor.opaque.as_bytes()).map_err(|_| {
                    reject(
                        ctx,
                        ErrorKind::InvalidInput,
                        "invalid Linear relation cursor",
                    )
                })?;
            if cursor.version != 1
                || matches!(cursor.direction, Direction::Parent) && cursor.native_cursor.is_some()
            {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "unsupported Linear relation cursor",
                ));
            }
            cursor
        } else {
            Cursor {
                version: 1,
                direction: Direction::Inverse,
                native_cursor: None,
            }
        };
        let id = issue_id(ctx, issue)?;
        let (field, next_direction) = match cursor.direction {
            Direction::Inverse => ("inverseRelations", Some(Direction::Outgoing)),
            Direction::Outgoing => ("relations", Some(Direction::Parent)),
            Direction::Parent => ("parent", None),
        };
        if field == "parent" {
            let data=self.graphql(ctx,format!("query AdmParent($id:String!) {{ issue(id:$id) {{ {REF} parent {{ {REF} }} }} }}"),json!({"id":id}),RequestRole::Read,None).await?;
            let row = data.get("issue").cloned().ok_or_else(|| invalid(ctx))?;
            let root = native_ref(
                ctx,
                serde_json::from_value(row.clone()).map_err(|_| invalid(ctx))?,
                true,
            )?;
            if !same(&root, issue) {
                return Err(invalid(ctx));
            }
            let parent: Option<NativeRef> =
                serde_json::from_value(row.get("parent").cloned().ok_or_else(|| invalid(ctx))?)
                    .map_err(|_| invalid(ctx))?;
            let items = match parent {
                Some(parent) => vec![parent_edge(ctx, root, native_ref(ctx, parent, true)?)?],
                None => vec![],
            };
            return Ok(success(
                ctx,
                ResultData::Relationships(Page {
                    items,
                    continuation: None,
                    completeness: Completeness::Complete,
                }),
            ));
        }
        let native_request = PageRequest {
            size: request.size,
            continuation: cursor.native_cursor,
        };
        let after = after(ctx, &native_request, None)?;
        let document = format!(
            "query AdmRelations($id:String!,$first:Int!,$after:String) {{ issue(id:$id) {{ {REF} {field}(first:$first,after:$after) {{ nodes {{ {REL} }} {PAGE} }} }} }}"
        );
        let data = self
            .graphql(
                ctx,
                document,
                json!({"id":id,"first":request.size,"after":after}),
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
        if !same(&root, issue) {
            return Err(invalid(ctx));
        }
        let native: Connection<NativeRelation> =
            serde_json::from_value(row.get(field).cloned().ok_or_else(|| invalid(ctx))?)
                .map_err(|_| invalid(ctx))?;
        let page = connection(ctx, native, &native_request, None, false)?;
        let items = page
            .items
            .into_iter()
            .map(|row| self.relation(ctx, row, &root))
            .collect::<NativeResult<Vec<_>>>()?;
        let continuation = if page.continuation.is_some() {
            Some(next(ctx, cursor.direction, page.continuation)?)
        } else {
            Some(next(ctx, next_direction.unwrap(), None)?)
        };
        Ok(success(
            ctx,
            ResultData::Relationships(Page {
                items,
                continuation,
                completeness: Completeness::More,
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
        let a = issue_id(ctx, issue)?;
        let b = issue_id(ctx, other)?;
        if a.eq_ignore_ascii_case(b) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "native Linear self-edge",
            ));
        }
        let snapshot = self.snapshot(ctx, issue).await?;
        let root = native_ref(ctx, snapshot.root, true)?;
        let other = self.get(ctx, other).await?.reference;
        if kind == RelationshipKind::ChildOf {
            if let Some(parent) = snapshot.parent
                && !parent.id.eq_ignore_ascii_case(b)
            {
                return Err(reject(
                    ctx,
                    ErrorKind::Conflict,
                    "Linear issue already has another native parent; it was not transferred",
                ));
            }
            let record = self
                .mutation_issue(ctx, "issueUpdate", Some(a), json!({"parentId":b}))
                .await?;
            let parent: IssueRef = serde_json::from_value(
                record
                    .provider_data
                    .get("parent")
                    .cloned()
                    .ok_or_else(|| invalid(ctx))?,
            )
            .map_err(|_| invalid(ctx))?;
            if !same(&parent, &other) {
                return Err(invalid(ctx));
            }
            return Ok(success(
                ctx,
                ResultData::Relationship(parent_edge(ctx, root, other)?),
            ));
        }
        if snapshot.relations.page_info.has_next_page
            || snapshot.inverse_relations.page_info.has_next_page
        {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "bounded Linear preflight cannot exclude a conflicting/duplicate relation; no unbounded scan or native replacement was performed",
            ));
        }
        let native_type = if kind == RelationshipKind::BlockedBy {
            "blocks"
        } else {
            "related"
        };
        let (source, target) = if kind == RelationshipKind::BlockedBy {
            (b, a)
        } else {
            (a, b)
        };
        for relation in snapshot
            .relations
            .nodes
            .into_iter()
            .chain(snapshot.inverse_relations.nodes)
        {
            let pair = relation.issue.id.eq_ignore_ascii_case(a)
                && relation.related_issue.id.eq_ignore_ascii_case(b)
                || relation.issue.id.eq_ignore_ascii_case(b)
                    && relation.related_issue.id.eq_ignore_ascii_case(a);
            if pair
                && (relation.kind != native_type
                    || native_type == "blocks"
                        && (!relation.issue.id.eq_ignore_ascii_case(source)
                            || !relation.related_issue.id.eq_ignore_ascii_case(target)))
            {
                return Err(reject(
                    ctx,
                    ErrorKind::Conflict,
                    "Linear native upsert would replace another relationship or merge/unmerge; no ordinary related approximation was sent",
                ));
            }
        }
        let document = format!(
            "mutation AdmRelation($input:IssueRelationCreateInput!) {{ issueRelationCreate(input:$input) {{ success issueRelation {{ {REL} }} }} }}"
        );
        let data = self
            .graphql(
                ctx,
                document,
                json!({"input":{"issueId":source,"relatedIssueId":target,"type":native_type}}),
                RequestRole::Mutation,
                Some("issueRelationCreate"),
            )
            .await?;
        let native: NativeRelation = serde_json::from_value(
            data.get("issueRelationCreate")
                .and_then(|p| p.get("issueRelation"))
                .cloned()
                .ok_or_else(|| invalid(ctx))?,
        )
        .map_err(|_| invalid(ctx))?;
        let relation = self.relation(ctx, native, &root)?;
        if relation.kind != kind || !same(&relation.issue, &root) || !same(&relation.other, &other)
        {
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
        issue_id(ctx, issue)?;
        if !uuid(id) {
            let key: ParentKey = crate::run_store::decode(id.as_bytes()).map_err(|_| {
                reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "invalid native Linear relation UUID or parent-field key",
                )
            })?;
            if key.version != 1
                || key.connection_fingerprint != ctx.prepared.connection_fingerprint
                || !same(&key.issue, issue)
            {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "foreign scoped Linear parent key",
                ));
            }
            let snapshot = self.snapshot(ctx, issue).await?;
            let root = native_ref(ctx, snapshot.root, true)?;
            let parent = snapshot.parent.ok_or_else(|| {
                reject(
                    ctx,
                    ErrorKind::NotFoundOrInaccessible,
                    "native Linear parent is missing or inaccessible",
                )
            })?;
            if !same(&native_ref(ctx, parent, true)?, &key.parent) {
                return Err(reject(
                    ctx,
                    ErrorKind::Conflict,
                    "Linear native parent changed; a different parent was not cleared",
                ));
            }
            let record = self
                .mutation_issue(
                    ctx,
                    "issueUpdate",
                    Some(issue_id(ctx, issue)?),
                    json!({"parentId":null}),
                )
                .await?;
            if !record
                .provider_data
                .get("parent")
                .is_some_and(Value::is_null)
            {
                return Err(invalid(ctx));
            }
            return Ok(success(
                ctx,
                ResultData::Acknowledgement {
                    reference: Some(root),
                },
            ));
        }
        let document =
            format!("query AdmRelation($id:String!) {{ issueRelation(id:$id) {{ {REL} }} }}");
        let data = self
            .graphql(ctx, document, json!({"id":id}), RequestRole::Read, None)
            .await?;
        let native: NativeRelation = serde_json::from_value(
            data.get("issueRelation")
                .cloned()
                .ok_or_else(|| invalid(ctx))?,
        )
        .map_err(|_| invalid(ctx))?;
        if !native.id.eq_ignore_ascii_case(id) {
            return Err(invalid(ctx));
        }
        self.relation(ctx, native, issue)?;
        let data=self.graphql(ctx,"mutation AdmRemoveRelation($id:String!) { issueRelationDelete(id:$id) { success entityId } }".into(),json!({"id":id}),RequestRole::Mutation,Some("issueRelationDelete")).await?;
        if !data
            .get("issueRelationDelete")
            .and_then(|r| r.get("entityId"))
            .and_then(|v| v.as_str())
            .is_some_and(|entity| entity.eq_ignore_ascii_case(id))
        {
            return Err(invalid(ctx));
        }
        Ok(success(
            ctx,
            ResultData::Acknowledgement {
                reference: Some(issue.clone()),
            },
        ))
    }
}
