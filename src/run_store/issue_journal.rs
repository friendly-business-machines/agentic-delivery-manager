use super::*;
use crate::runner::issue_records::*;

pub(super) struct Changes {
    pub operations: Vec<IssueOperationRecord>,
    pub bindings: Vec<IssueBindingRecord>,
    pub results: Vec<IssueResultRecord>,
    pub reconciliation: Vec<IssueReconciliationRecord>,
}
fn validate_consistency(state: &RunState, ledger: &IssueLedger) -> Result<()> {
    if (state.runtime.clock_paused
        || matches!(state.phase, Phase::Paused | Phase::Completed { .. }))
        && ledger.operations.iter().any(|(op, record)| {
            record.stage == IssueSendStage::MayHaveStarted && !ledger.results.contains_key(op)
        })
    {
        return Err("cannot claim issue quiescence with an unresolved released call".into());
    }
    Ok(())
}

fn validate_operation(
    db: &Connection,
    header: &FrozenRun,
    state: &RunState,
    record: &IssueOperationRecord,
) -> Result<()> {
    let request = &record.prepared;
    internal_identity(request.operation.as_str(), "operation", state.next_sequence)?;
    internal_identity(request.visit.as_str(), "visit", state.next_sequence)?;
    let visit: Visit = existing(db, "visits", request.visit.as_str())?
        .ok_or("issue journal references missing visit")?;
    record.validate(header, &visit)?;
    if record.stage == IssueSendStage::Prepared && state.uncertain.contains_key(&request.operation)
    {
        return Err("never-released issue intent cannot be possibly sent".into());
    }
    Ok(())
}
fn validate_binding(
    header: &FrozenRun,
    state: &RunState,
    binding: &IssueBindingRecord,
    ledger: &IssueLedger,
) -> Result<()> {
    binding.validate(header)?;
    internal_identity(binding.token.as_str(), "token", state.next_sequence)?;
    // This is the latest captured visit snapshot, not the current binding
    // authority. An ordinary later node may legitimately change the task.
    if !ledger
        .operations
        .values()
        .any(|record| record.prepared.binding_snapshot.as_ref() == Some(binding))
    {
        return Err("issue binding lacks an attributable captured visit".into());
    }
    Ok(())
}
fn validate_result(
    db: &Connection,
    header: &FrozenRun,
    state: &RunState,
    ledger: &IssueLedger,
    result: &IssueResultRecord,
) -> Result<()> {
    let receipt = &result.receipt;
    internal_identity(receipt.operation.as_str(), "operation", state.next_sequence)?;
    internal_identity(receipt.visit.as_str(), "visit", state.next_sequence)?;
    let visit: Visit = existing(db, "visits", receipt.visit.as_str())?
        .ok_or("issue result references missing visit")?;
    let operation = ledger.operations.get(&receipt.operation);
    result.validate(header, &visit, operation.map(|r| &r.prepared))?;
    if visit.started && !receipt.origin.external_started() {
        return Err("issue result cannot erase external start evidence".into());
    }
    match receipt.origin {
        IssueResultOrigin::Provider { .. }
            if operation.is_none_or(|r| r.stage != IssueSendStage::MayHaveStarted) =>
        {
            return Err("provider result lacks committed send release".into());
        }
        IssueResultOrigin::Local
            if operation.is_some_and(|r| r.stage != IssueSendStage::Prepared) =>
        {
            return Err("local result cannot deny a possibly sent operation".into());
        }
        _ => {}
    }
    if state.uncertain.contains_key(&receipt.operation) {
        return Err("confirmed issue result cannot remain uncertain".into());
    }
    Ok(())
}
pub(super) fn load(db: &Connection, header: &FrozenRun, state: &RunState) -> Result<IssueLedger> {
    if header.format_version == 1 {
        return Ok(IssueLedger::default());
    }
    let mut ledger = IssueLedger::default();
    let mut query = db
        .prepare("SELECT operation,visit,data FROM issue_operations")
        .map_err(error)?;
    let mut rows = query.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let operation: String = row.get(0).map_err(error)?;
        let visit: String = row.get(1).map_err(error)?;
        let record: IssueOperationRecord = decode(&row.get::<_, Vec<u8>>(2).map_err(error)?)?;
        if operation != record.prepared.operation.as_str()
            || visit != record.prepared.visit.as_str()
        {
            return Err("issue journal columns differ from captured evidence".into());
        }
        validate_operation(db, header, state, &record)?;
        ledger
            .operations
            .insert(record.prepared.operation.clone(), record);
    }
    let mut query = db
        .prepare("SELECT token,data FROM issue_bindings")
        .map_err(error)?;
    let mut rows = query.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let token: String = row.get(0).map_err(error)?;
        let binding: IssueBindingRecord = decode(&row.get::<_, Vec<u8>>(1).map_err(error)?)?;
        if token != binding.token.as_str() {
            return Err("issue binding ledger key mismatch".into());
        }
        validate_binding(header, state, &binding, &ledger)?;
        ledger.bindings.insert(binding.token.clone(), binding);
    }
    let mut query = db
        .prepare("SELECT operation,visit,data FROM issue_results")
        .map_err(error)?;
    let mut rows = query.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let operation: String = row.get(0).map_err(error)?;
        let visit: String = row.get(1).map_err(error)?;
        let result: IssueResultRecord = decode(&row.get::<_, Vec<u8>>(2).map_err(error)?)?;
        if operation != result.receipt.operation.as_str() || visit != result.receipt.visit.as_str()
        {
            return Err("issue result ledger key mismatch".into());
        }
        validate_result(db, header, state, &ledger, &result)?;
        ledger
            .results
            .insert(result.receipt.operation.clone(), result);
    }
    let mut query = db
        .prepare("SELECT revision,operation,data FROM issue_reconciliation")
        .map_err(error)?;
    let mut rows = query.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let revision: u64 = row.get(0).map_err(error)?;
        let operation: String = row.get(1).map_err(error)?;
        let evidence: IssueReconciliationRecord =
            decode(&row.get::<_, Vec<u8>>(2).map_err(error)?)?;
        if evidence.revision != revision || evidence.operation.as_str() != operation {
            return Err("issue reconciliation ledger key mismatch".into());
        }
        evidence.validate(header, state, &ledger)?;
        ledger.reconciliation.insert(revision, evidence);
    }
    validate_consistency(state, &ledger)?;
    let mut query = db.prepare("SELECT data FROM visits").map_err(error)?;
    let mut rows = query.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let visit: Visit = decode(&row.get::<_, Vec<u8>>(0).map_err(error)?)?;
        validate_visit(header, &ledger, &visit)?;
    }
    Ok(ledger)
}
fn validate_visit(header: &FrozenRun, ledger: &IssueLedger, visit: &Visit) -> Result<()> {
    if matches!(
        header.graph().node(&visit.node),
        Some(crate::model::Node::Issue { .. })
    ) {
        let operation = visit
            .operation
            .as_ref()
            .ok_or("issue visit lacks operation")?;
        let prepared = ledger.operations.get(operation);
        let result = ledger.results.get(operation);
        if let Some(prepared) = prepared {
            prepared.validate(header, visit)?;
        }
        if prepared.is_none() && result.is_none() {
            return Err("issue visit lacks durable request or local rejection".into());
        }
        if let Some(completion) = &visit.completion {
            let result = result.ok_or("issue receipt lacks its durable result")?;
            if result.completion()? != *completion
                || visit.started != result.receipt.origin.external_started()
            {
                return Err("issue completion disagrees with its durable result".into());
            }
        }
    }
    Ok(())
}
pub(super) fn write(
    tx: &Transaction<'_>,
    current: &RunView,
    state: &RunState,
    visits: &BTreeMap<VisitId, Visit>,
    changes: Changes,
) -> Result<IssueLedger> {
    let Changes {
        operations,
        bindings,
        results,
        reconciliation,
    } = changes;
    if current.header.format_version == 1 {
        if !operations.is_empty()
            || !bindings.is_empty()
            || !results.is_empty()
            || !reconciliation.is_empty()
        {
            return Err("issue journal requires version 2".into());
        }
        return Ok(IssueLedger::default());
    }
    let mut ledger = current.issues.clone();
    let mut seen = std::collections::BTreeSet::new();
    for record in operations {
        if !seen.insert(record.prepared.operation.clone()) {
            return Err("duplicate issue operation update in one transaction".into());
        }
        validate_operation(tx, &current.header, state, &record)?;
        let key = &record.prepared.operation;
        if ledger.results.contains_key(key) && ledger.operations.get(key) != Some(&record) {
            return Err("resolved issue operation cannot release a new send".into());
        }
        if let Some(old) = ledger.operations.get(key) {
            if old.prepared != record.prepared {
                return Err("attempt to replace immutable prepared issue request".into());
            }
            if old.stage == IssueSendStage::MayHaveStarted
                && record.stage != IssueSendStage::MayHaveStarted
            {
                return Err("issue send boundary cannot regress".into());
            }
        } else if record.stage != IssueSendStage::Prepared {
            return Err("issue operation must first commit prepared intent".into());
        }
        tx.execute("INSERT INTO issue_operations(operation,visit,data) VALUES (?,?,?) ON CONFLICT(operation) DO UPDATE SET data=excluded.data",
            params![key.as_str(),record.prepared.visit.as_str(),encode(&record)?]).map_err(error)?;
        ledger.operations.insert(key.clone(), record);
    }
    let mut seen = std::collections::BTreeSet::new();
    for binding in bindings {
        if !seen.insert(binding.token.clone()) {
            return Err("duplicate issue binding update in one transaction".into());
        }
        validate_binding(&current.header, state, &binding, &ledger)?;
        tx.execute("INSERT INTO issue_bindings(token,data) VALUES (?,?) ON CONFLICT(token) DO UPDATE SET data=excluded.data",
            params![binding.token.as_str(),encode(&binding)?]).map_err(error)?;
        ledger.bindings.insert(binding.token.clone(), binding);
    }
    let mut seen = std::collections::BTreeSet::new();
    for result in results {
        let key = &result.receipt.operation;
        if !seen.insert(key.clone()) {
            return Err("duplicate issue result update in one transaction".into());
        }
        validate_result(tx, &current.header, state, &ledger, &result)?;
        if let Some(old) = ledger.results.get(key) {
            if old.receipt != result.receipt {
                return Err("attempt to overwrite immutable issue result".into());
            }
            if old
                .artifact
                .as_ref()
                .is_some_and(|a| matches!(a.publication, IssuePublication::Published { .. }))
                && old.artifact != result.artifact
            {
                return Err("published issue artifact cannot regress or change".into());
            }
        } else {
            if result
                .artifact
                .as_ref()
                .is_some_and(|a| !matches!(a.publication, IssuePublication::Pending))
            {
                return Err("issue result must commit before artifact publication".into());
            }
            if matches!(result.receipt.origin, IssueResultOrigin::Provider { .. })
                && current
                    .issues
                    .operations
                    .get(key)
                    .is_none_or(|r| r.stage != IssueSendStage::MayHaveStarted)
            {
                return Err("issue send release must commit before provider result".into());
            }
        }
        tx.execute("INSERT INTO issue_results(operation,visit,data) VALUES (?,?,?) ON CONFLICT(operation) DO UPDATE SET data=excluded.data",
            params![key.as_str(),result.receipt.visit.as_str(),encode(&result)?]).map_err(error)?;
        ledger.results.insert(key.clone(), result);
    }
    let mut seen = std::collections::BTreeSet::new();
    for evidence in reconciliation {
        if !seen.insert(evidence.revision) {
            return Err("duplicate reconciliation revision".into());
        }
        evidence.validate(&current.header, state, &ledger)?;
        if let Some(old) = ledger.reconciliation.get(&evidence.revision) {
            if old != &evidence {
                return Err("immutable issue reconciliation evidence changed".into());
            }
        } else if evidence.expected_revision != current.state.revision
            || evidence.revision != state.revision
            || evidence.epoch != state.epoch
            || current.issues.results.contains_key(&evidence.operation)
            || current
                .issues
                .operations
                .get(&evidence.operation)
                .is_none_or(|r| r.stage != IssueSendStage::MayHaveStarted)
        {
            return Err("stale or inapplicable issue reconciliation guard".into());
        }
        tx.execute("INSERT INTO issue_reconciliation(revision,operation,data) VALUES (?,?,?) ON CONFLICT(revision) DO NOTHING",
            params![number(evidence.revision)?,evidence.operation.as_str(),encode(&evidence)?]).map_err(error)?;
        ledger.reconciliation.insert(evidence.revision, evidence);
    }
    validate_consistency(state, &ledger)?;
    for visit in visits.values() {
        validate_visit(&current.header, &ledger, visit)?;
        if matches!(&visit.completion, Some(Completion::Issue { .. }))
            && visit
                .operation
                .as_ref()
                .is_none_or(|op| !current.issues.results.contains_key(op))
        {
            return Err("issue result must be durable before final completion".into());
        }
    }
    Ok(ledger)
}
