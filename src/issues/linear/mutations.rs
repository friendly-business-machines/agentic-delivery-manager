use super::*;
fn ids(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<()> {
    if values.iter().any(|id| !uuid(id)) {
        return Err(reject(
            ctx,
            ErrorKind::InvalidInput,
            "Linear mutation selectors must be native UUIDs, not names or display identifiers",
        ));
    }
    Ok(())
}
fn assignment(ctx: &TrackerContext<'_>, values: &[String]) -> NativeResult<Value> {
    if values.len() > 1 {
        return Err(reject(
            ctx,
            ErrorKind::Unsupported,
            "Linear has one scalar assignee; multiple assignees are not approximated",
        ));
    }
    ids(ctx, values)?;
    Ok(values.first().map_or(Value::Null, |id| id.clone().into()))
}
fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}
fn confirms_labels(record: &IssueRecord, patch: &CollectionPatch) -> bool {
    if record.provider_data.contains_key("labels_incomplete") {
        return false;
    }
    let has = |id: &str| record.labels.iter().any(|label| same_id(&label.id, id));
    match patch {
        CollectionPatch::Set { values } => {
            record.labels.len() == values.len() && values.iter().all(|id| has(id))
        }
        CollectionPatch::Delta { add, remove } => {
            add.iter().all(|id| has(id)) && remove.iter().all(|id| !has(id))
        }
    }
}
impl LinearAdapter {
    async fn resolve_state(
        &self,
        ctx: &TrackerContext<'_>,
        status: &NativeStatus,
    ) -> NativeResult<String> {
        let mut filter = serde_json::Map::new();
        if let Some(id) = &status.id {
            if !uuid(id) {
                return Err(reject(
                    ctx,
                    ErrorKind::InvalidInput,
                    "Linear state IDs must be native UUIDs",
                ));
            }
            filter.insert("id".into(), json!({"eq":id}));
        }
        if let Some(name) = &status.name {
            filter.insert("name".into(), json!({"eq":name}));
        }
        let document = format!(
            "query AdmState($team:String!,$filter:WorkflowStateFilter!) {{ team(id:$team) {{ id states(first:2,filter:$filter) {{ nodes {{ id name }} {PAGE} }} }} }}"
        );
        let scope = team(ctx)?;
        let data = self
            .graphql(
                ctx,
                document,
                json!({"team":scope,"filter":filter}),
                RequestRole::Read,
                None,
            )
            .await?;
        let row = data.get("team").ok_or_else(|| invalid(ctx))?;
        if !row
            .get("id")
            .and_then(|v| v.as_str())
            .is_some_and(|id| same_id(id, scope))
        {
            return Err(invalid(ctx));
        }
        let native: Connection<Named> =
            serde_json::from_value(row.get("states").cloned().ok_or_else(|| invalid(ctx))?)
                .map_err(|_| invalid(ctx))?;
        if native.nodes.len() > 2 {
            return Err(invalid(ctx));
        }
        if native.nodes.len() > 1 || native.page_info.has_next_page {
            return Err(reject(
                ctx,
                ErrorKind::Conflict,
                "Linear native state selector is ambiguous; no first-state guess was made",
            ));
        }
        let state = native
            .nodes
            .into_iter()
            .next()
            .ok_or_else(|| {
                reject(
                    ctx,
                    ErrorKind::NotFoundOrInaccessible,
                    "Linear native team state is missing or inaccessible",
                )
            })?
            .entry(ctx)?;
        if status.id.as_ref().is_some_and(|id| !same_id(id, &state.id))
            || status.name.as_ref().is_some_and(|name| name != &state.name)
        {
            return Err(invalid(ctx));
        }
        Ok(state.id)
    }
    pub(super) async fn mutation_issue(
        &self,
        ctx: &TrackerContext<'_>,
        root: &str,
        id: Option<&str>,
        input: Value,
    ) -> NativeResult<IssueRecord> {
        let (document, variables) = if let Some(id) = id {
            (
                format!(
                    "mutation AdmUpdate($id:String!,$input:IssueUpdateInput!) {{ issueUpdate(id:$id,input:$input) {{ success issue {{ {ISSUE} }} }} }}"
                ),
                json!({"id":id,"input":input}),
            )
        } else {
            (
                format!(
                    "mutation AdmCreate($input:IssueCreateInput!) {{ issueCreate(input:$input) {{ success issue {{ {ISSUE} }} }} }}"
                ),
                json!({"input":input}),
            )
        };
        let data = self
            .graphql(ctx, document, variables, RequestRole::Mutation, Some(root))
            .await?;
        let value = data
            .get(root)
            .and_then(|p| p.get("issue"))
            .cloned()
            .ok_or_else(|| invalid(ctx))?;
        let record = self.record(ctx, value)?;
        if let Some(expected) = id
            && !matches!(&record.reference.native,NativeIssueId::Linear {id,..} if same_id(id,expected))
        {
            return Err(invalid(ctx));
        }
        Ok(record)
    }
    pub(super) async fn create(
        &self,
        ctx: &TrackerContext<'_>,
        fields: &CreateFields,
    ) -> NativeResult<IssueCallOutcome> {
        if !fields.provider_fields.is_empty() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "unsupported Linear create fields, templates, delegation, and imports are not silently applied",
            ));
        }
        assignment(ctx, &fields.assignees)?;
        ids(ctx, &fields.labels)?;
        let mut input =
            json!({"teamId":team(ctx)?,"title":fields.title,"useDefaultTemplate":false});
        if let Some(text) = &fields.description {
            input["description"] = text.clone().into();
        }
        if !fields.labels.is_empty() {
            input["labelIds"] = json!(fields.labels);
        }
        if !fields.assignees.is_empty() {
            input["assigneeId"] = assignment(ctx, &fields.assignees)?;
        }
        let state = if let Some(status) = &fields.status {
            let state = self.resolve_state(ctx, status).await?;
            input["stateId"] = state.clone().into();
            Some(state)
        } else {
            None
        };
        let record = self.mutation_issue(ctx, "issueCreate", None, input).await?;
        if record.title != fields.title
            || fields
                .description
                .as_ref()
                .is_some_and(|text| record.description.as_deref().unwrap_or("") != text)
            || state.as_ref().is_some_and(|id| {
                !record
                    .status
                    .id
                    .as_ref()
                    .is_some_and(|actual| same_id(actual, id))
            })
            || !fields.labels.is_empty()
                && (record.provider_data.contains_key("labels_incomplete")
                    || fields
                        .labels
                        .iter()
                        .any(|id| !record.labels.iter().any(|l| same_id(id, &l.id))))
            || fields.assignees.first().is_some_and(|id| {
                record.assignees.len() != 1 || !same_id(id, &record.assignees[0].id)
            })
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    pub(super) async fn update(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        patch: &IssuePatch,
    ) -> NativeResult<IssueCallOutcome> {
        if !patch.provider_fields.is_empty() {
            return Err(reject(
                ctx,
                ErrorKind::Unsupported,
                "unsupported Linear update fields are not translated into team moves, delegation, or lifecycle automation",
            ));
        }
        let id = issue_id(ctx, issue)?;
        let mut input = serde_json::Map::new();
        if let Some(title) = &patch.title {
            input.insert("title".into(), title.clone().into());
        }
        match &patch.description {
            FieldPatch::Omitted => {}
            FieldPatch::Clear => {
                input.insert("description".into(), "".into());
            }
            FieldPatch::Set(text) => {
                input.insert("description".into(), text.clone().into());
            }
        }
        if let Some(labels) = &patch.labels {
            match labels {
                CollectionPatch::Set { values } => {
                    ids(ctx, values)?;
                    input.insert("labelIds".into(), json!(values));
                }
                CollectionPatch::Delta { add, remove } => {
                    ids(ctx, add)?;
                    ids(ctx, remove)?;
                    if !add.is_empty() {
                        input.insert("addedLabelIds".into(), json!(add));
                    }
                    if !remove.is_empty() {
                        input.insert("removedLabelIds".into(), json!(remove));
                    }
                }
            }
        }
        if let Some(assignees) = &patch.assignees {
            let CollectionPatch::Set { values } = assignees else {
                return Err(reject(
                    ctx,
                    ErrorKind::Unsupported,
                    "Linear scalar assignment has no native incremental add/remove; no read-modify-write or claim is substituted",
                ));
            };
            input.insert("assigneeId".into(), assignment(ctx, values)?);
        }
        self.get(ctx, issue).await?;
        let record = self
            .mutation_issue(ctx, "issueUpdate", Some(id), input.into())
            .await?;
        let body_ok = match &patch.description {
            FieldPatch::Omitted => true,
            FieldPatch::Clear => record.description.as_deref().is_none_or(str::is_empty),
            FieldPatch::Set(text) => record.description.as_deref().unwrap_or("") == text,
        };
        if !body_ok
            || patch
                .title
                .as_ref()
                .is_some_and(|title| record.title != *title)
            || patch
                .labels
                .as_ref()
                .is_some_and(|labels| !confirms_labels(&record, labels))
            || matches!(&patch.assignees,Some(CollectionPatch::Set {values}) if record.assignees.len()!=values.len()||values.first().is_some_and(|id|!same_id(id,&record.assignees[0].id)))
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
    pub(super) async fn transition(
        &self,
        ctx: &TrackerContext<'_>,
        issue: &IssueRef,
        status: &NativeStatus,
    ) -> NativeResult<IssueCallOutcome> {
        let id = issue_id(ctx, issue)?;
        if status.id.as_ref().is_some_and(|id| !uuid(id)) {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "Linear state IDs must be native UUIDs",
            ));
        }
        self.get(ctx, issue).await?;
        let state = self.resolve_state(ctx, status).await?;
        let record = self
            .mutation_issue(ctx, "issueUpdate", Some(id), json!({"stateId":state}))
            .await?;
        if !record
            .status
            .id
            .as_ref()
            .is_some_and(|id| same_id(id, &state))
        {
            return Err(invalid(ctx));
        }
        Ok(success(ctx, ResultData::Issue(Box::new(record))))
    }
}
