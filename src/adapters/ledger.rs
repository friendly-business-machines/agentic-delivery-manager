//! Durable operation records and checked transitions; no native effects occur here.
use super::{
    contracts::*,
    inputs::{InputIdentity, InputState, NativeInput},
    lifecycle::StopProof,
    pi::sessions::{HistorySeal, SessionLease, SessionPlan, SessionWitness},
    receipts::CompletionProof,
    scope::ScopeReference,
};
use crate::{
    model::{Node, Skill},
    run_store::{self, CommitFault, FailureInjector, RunView},
    runner::{ports::*, records::*},
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub generation: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeBinding {
    pub scope: ScopeReference,
    pub process: Option<ProcessIdentity>,
    pub session: Option<String>,
    pub session_file: Option<PathBuf>,
    pub request_reference: Option<String>,
}
impl NativeBinding {
    /// Facts may be enriched once learned, never replaced or forgotten. Explicit
    /// continuation generation changes require their separate admission path.
    pub fn extends(&self, prior: &Self) -> bool {
        fn same_or_new<T: PartialEq>(old: &Option<T>, new: &Option<T>) -> bool {
            old.as_ref().is_none_or(|value| new.as_ref() == Some(value))
        }
        self.scope == prior.scope
            && same_or_new(&prior.process, &self.process)
            && same_or_new(&prior.session, &self.session)
            && same_or_new(&prior.session_file, &self.session_file)
            && same_or_new(&prior.request_reference, &self.request_reference)
    }
    pub fn verify(&self, binding: &OperationBinding) -> Result<()> {
        self.scope.verify(binding)?;
        if self
            .process
            .as_ref()
            .is_some_and(|p| p.pid == 0 || p.generation.trim().is_empty())
            || self.session.as_ref().is_some_and(|s| s.trim().is_empty())
            || self.session_file.as_ref().is_some_and(|p| {
                !p.is_absolute()
                    || p.to_str().is_none()
                    || p.components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
            })
            || self.session_file.is_some() && self.session.is_none()
            || self
                .request_reference
                .as_ref()
                .is_some_and(|s| s.trim().is_empty())
        {
            return Err("invalid attributable native binding".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum OperationStage {
    Prepared,
    ProvenUnstarted,
    Admitting,
    Running,
    Quiescent {
        continuable: bool,
    },
    Unknown {
        reason: String,
    },
    Completed {
        completion: Completion,
        acknowledged_revision: Option<u64>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationRecord {
    pub version: u32,
    pub sequence: u64,
    pub revision: u64,
    pub binding: OperationBinding,
    pub launch: LaunchBinding,
    pub scope: Option<ScopeReference>,
    pub native: Option<NativeBinding>,
    pub completion_proof: Option<CompletionProof>,
    pub stop_proof: Option<StopProof>,
    pub prior_attempts: Vec<StopProof>,
    pub initial_input: Option<NativeInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuations: Vec<super::pi::continuation::ContinuationAttempt>,
    pub pi_session: Option<SessionLease>,
    pub stage: OperationStage,
}
fn expected_request(core: &RunView, visit: &Visit, epoch: u64) -> Result<DispatchRequest> {
    let kind = match core
        .header
        .graph()
        .node(&visit.node)
        .ok_or("unknown journal visit node")?
    {
        Node::Agent {
            agent,
            session,
            outcomes,
            ..
        } => {
            let definition = core
                .header
                .factory
                .agents
                .get(agent)
                .ok_or("missing frozen agent")?;
            let skills = definition
                .skills
                .iter()
                .map(|name| {
                    let skill: Skill = core
                        .header
                        .factory
                        .skills
                        .get(name)
                        .ok_or("missing frozen skill")?
                        .clone();
                    Ok((name.clone(), Arc::new(skill)))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            RequestKind::Agent {
                agent: agent.clone(),
                harness: definition.harness.clone(),
                instructions: definition.instructions.clone(),
                outcomes: outcomes.clone(),
                skills,
                policy: *session,
                session: visit.session.clone().ok_or("journal agent lacks session")?,
            }
        }
        Node::Command { argv, .. } => RequestKind::Command { argv: argv.clone() },
        _ => return Err("journal visit is not an external operation".into()),
    };
    Ok(DispatchRequest {
        key: OperationKey {
            run: core.header.run.clone(),
            operation: visit
                .operation
                .clone()
                .ok_or("journal visit lacks operation")?,
        },
        visit: visit.id.clone(),
        epoch,
        node: visit.node.clone(),
        context: visit.context.clone(),
        lineage: visit.lineage.clone(),
        kind,
    })
}
fn persisted_visit(dir: &Path, core: &RunView, binding: &OperationBinding) -> Result<Visit> {
    if binding.key().run != core.header.run {
        return Err("journal operation belongs to another run".into());
    }
    let db = run_store::connection(&dir.join("run.sqlite3"), false)?;
    let bytes: Option<Vec<u8>> = db
        .query_row(
            "SELECT data FROM visits WHERE id=?",
            [binding.visit().as_str()],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let visit: Visit =
        run_store::decode(&bytes.ok_or("journal operation lacks a committed visit")?)?;
    if visit.id != *binding.visit() || visit.operation.as_ref() != Some(&binding.key().operation) {
        return Err("journal visit/operation mismatch".into());
    }
    Ok(visit)
}
impl OperationRecord {
    pub(crate) fn verify(&self, dir: &Path, core: &RunView) -> Result<()> {
        if ![1, 2].contains(&self.version)
            || self.sequence == 0
            || self.revision == 0
            || self.binding.epoch() > core.state.epoch
            || self.launch.project != core.header.project
            || self.launch.environment != core.header.environment
            || self.launch.factory_fingerprint.as_str() != core.header.fingerprint
        {
            return Err("invalid journal operation registration".into());
        }
        let visit = persisted_visit(dir, core, &self.binding)?;
        let request = expected_request(core, &visit, self.binding.epoch())?;
        self.binding.verify(&request, &self.launch)?;
        if let Some(scope) = &self.scope {
            scope.verify(&self.binding)?;
        }
        if let Some(native) = &self.native {
            native.verify(&self.binding)?;
            if self.scope.as_ref() != Some(&native.scope) {
                return Err("native scope identity changed".into());
            }
        }
        if let Some(session) = &self.pi_session {
            session.verify(dir, &request, &self.launch)?;
            if self.native.as_ref().is_some_and(|native| {
                native
                    .session
                    .as_ref()
                    .is_some_and(|id| id != &session.plan.native_id)
                    || native
                        .session_file
                        .as_ref()
                        .is_some_and(|path| path != &session.plan.file())
            }) {
                return Err("native Pi session differs from durable owned plan".into());
            }
        }
        self.verify_continuations()?;
        for input in self.initial_input.iter().chain(
            self.continuations
                .iter()
                .filter_map(|attempt| attempt.input.as_ref()),
        ) {
            input.verify(&self.binding)?;
        }
        if let Some(input) = self.current_input()
            && (!matches!(request.kind, RequestKind::Agent { .. })
                || !self
                    .native
                    .as_ref()
                    .is_some_and(|native| super::pi::continuation::matches_native(input, native)))
        {
            return Err("native input lacks matching agent operation/session reference".into());
        }
        if self.prior_attempts.len() > 32 {
            return Err("operation admission history bound exceeded".into());
        }
        for proof in &self.prior_attempts {
            proof.validate_identity(&self.binding)?;
        }
        if let Some(proof) = &self.stop_proof {
            proof.disposition(self)?;
        }
        match &self.stage {
            OperationStage::ProvenUnstarted => {
                if self
                    .stop_proof
                    .as_ref()
                    .ok_or("unstarted evidence lacks proof")?
                    .disposition(self)?
                    .is_some()
                    || self.native.is_some()
                {
                    return Err("unstarted evidence contradicts native admission".into());
                }
            }
            OperationStage::Quiescent { continuable } => {
                if self
                    .stop_proof
                    .as_ref()
                    .ok_or("quiescence lacks proof")?
                    .disposition(self)?
                    != Some(*continuable)
                {
                    return Err("quiescence and resumability proof disagree".into());
                }
            }
            OperationStage::Prepared if self.scope.is_some() || self.native.is_some() => {
                return Err("prepared operation already has admission facts".into());
            }
            OperationStage::Admitting if self.scope.is_none() => {
                return Err("admission lacks scope identity".into());
            }
            OperationStage::Running if self.scope.is_none() || self.native.is_none() => {
                return Err("native evidence is missing".into());
            }
            OperationStage::Unknown { reason } if reason.trim().is_empty() => {
                return Err("unknown state lacks reason".into());
            }
            OperationStage::Completed {
                completion,
                acknowledged_revision,
            } => {
                if let Some(revision) = acknowledged_revision
                    && (*revision == 0
                        || *revision > core.state.revision
                        || visit.completion.as_ref() != Some(completion)
                        || visit.status != VisitStatus::Completed)
                {
                    return Err("acknowledgement has no matching durable runner receipt".into());
                }
                self.completion_proof
                    .as_ref()
                    .ok_or("completed receipt lacks native proof")?
                    .verify(self, completion)?;
                completion.outcome(
                    core.header
                        .graph()
                        .node(&visit.node)
                        .ok_or("unknown completion node")?,
                )?;
            }
            _ => {}
        }
        if !matches!(self.stage, OperationStage::Completed { .. })
            && self.completion_proof.is_some()
        {
            return Err("noncompleted operation has a completion proof".into());
        }
        Ok(())
    }
    /// Durable historical evidence alone never proves an old Running/Admitting
    /// operation is running NOW. Its native scope must be inspected independently.
    pub fn evidence(&self) -> Evidence {
        match &self.stage {
            OperationStage::Prepared | OperationStage::ProvenUnstarted => Evidence::NeverStarted,
            OperationStage::Quiescent { .. } => Evidence::Suspended,
            OperationStage::Completed { completion, .. } => Evidence::Completed(completion.clone()),
            OperationStage::Unknown { reason } => Evidence::Unknown(reason.clone()),
            OperationStage::Admitting | OperationStage::Running => {
                Evidence::Unknown("native operation requires independent inspection".into())
            }
        }
    }
}
pub(crate) enum Mutation {
    Prepare {
        request: DispatchRequest,
        launch: LaunchBinding,
    },
    ReportInput {
        key: OperationKey,
        identity: InputIdentity,
        state: Option<InputState>,
    },
    ClaimCurrent {
        key: OperationKey,
        epoch: u64,
    },
    Claim {
        request: DispatchRequest,
        launch: LaunchBinding,
    },
    Admit {
        key: OperationKey,
        epoch: u64,
        scope: ScopeReference,
    },
    Continue {
        key: OperationKey,
        epoch: u64,
        revision: u64,
        scope: ScopeReference,
    },
    Accepted {
        key: OperationKey,
        epoch: u64,
        native: NativeBinding,
    },
    Unknown {
        key: OperationKey,
        epoch: u64,
        reason: String,
    },
    Complete {
        key: OperationKey,
        epoch: u64,
        completion: Completion,
        proof: CompletionProof,
    },
    Acknowledge {
        key: OperationKey,
        epoch: u64,
        acknowledgement: ReceiptAck,
    },
    Stopped {
        key: OperationKey,
        epoch: u64,
        proof: StopProof,
    },
    InputAdmit {
        key: OperationKey,
        epoch: u64,
        input: NativeInput,
    },
    InputStatus {
        key: OperationKey,
        epoch: u64,
        reference: String,
        scope: ScopeReference,
        state: InputState,
    },
    InputObserved {
        key: OperationKey,
        epoch: u64,
        reference: String,
        scope: ScopeReference,
    },
    PiSessionReserve {
        key: OperationKey,
        epoch: u64,
    },
    PiSessionReady {
        key: OperationKey,
        epoch: u64,
        revision: u64,
        witness: SessionWitness,
    },
    PiSessionCheckpoint {
        key: OperationKey,
        epoch: u64,
        revision: u64,
        seal: HistorySeal,
    },
}
impl Mutation {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Prepare { .. } => "register",
            Self::Claim { .. } | Self::ClaimCurrent { .. } => "claim_epoch",
            Self::Admit { .. } => "admit",
            Self::Accepted { .. } => "native_acceptance",
            Self::Continue { .. } => "continuation_admission",
            Self::Unknown { .. } => "unknown",
            Self::Complete { .. } => "completion",
            Self::Acknowledge { .. } => "acknowledge",
            Self::Stopped { .. } => "quiescence",
            Self::InputAdmit { .. } => "input_admission",
            Self::InputStatus { .. } => "input_disposition",
            Self::InputObserved { .. } => "input_observed",
            Self::ReportInput { state: Some(_), .. } => "input_disposition",
            Self::ReportInput { state: None, .. } => "input_observed",
            Self::PiSessionReserve { .. } => "pi_session_reserve",
            Self::PiSessionReady { .. } => "pi_session_ready",
            Self::PiSessionCheckpoint { .. } => "pi_session_checkpoint",
        }
    }
}
fn find(db: &Connection, key: &OperationKey, max_bytes: usize) -> Result<Option<OperationRecord>> {
    let size: Option<usize> = db
        .query_row(
            "SELECT length(data) FROM operations WHERE id=?",
            [key.operation.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| "journal operation length unavailable")?;
    if size.is_some_and(|size| size > max_bytes) {
        return Err("journal operation exceeds size bound before decode".into());
    }
    let bytes: Option<Vec<u8>> = db
        .query_row(
            "SELECT data FROM operations WHERE id=?",
            [key.operation.as_str()],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    bytes.map(|b| run_store::decode(&b)).transpose()
}
pub(crate) fn verify_session_links(
    operations: &BTreeMap<OperationId, OperationRecord>,
) -> Result<()> {
    let mut records: Vec<_> = operations.values().collect();
    records.sort_by_key(|record| record.sequence);
    let mut latest: BTreeMap<SessionId, &OperationRecord> = BTreeMap::new();
    for record in records {
        let Some(lease) = &record.pi_session else {
            continue;
        };
        if let Some(prior) = latest.get(&lease.plan.session) {
            let previous = prior
                .pi_session
                .as_ref()
                .ok_or("missing prior Pi session binding")?;
            if lease.plan.policy != crate::model::SessionPolicy::ReuseTask
                || lease.predecessor.as_ref() != Some(&prior.binding.key().operation)
                || lease.plan != previous.plan
                || lease.witness != previous.witness
                || previous.checkpoint.is_none()
                || lease.baseline != previous.checkpoint
                || !matches!(prior.stage, OperationStage::Completed { .. })
            {
                return Err("Pi session has conflicting holder/lineage/history provenance".into());
            }
        } else if lease.predecessor.is_some() || lease.baseline.is_some() {
            return Err("Pi session predecessor is missing".into());
        }
        latest.insert(lease.plan.session.clone(), record);
    }
    Ok(())
}
fn reserve_pi_session(
    db: &Connection,
    dir: &Path,
    core: &RunView,
    record: &OperationRecord,
    request: &DispatchRequest,
    max_bytes: usize,
) -> Result<SessionLease> {
    let RequestKind::Agent {
        agent,
        policy,
        session,
        ..
    } = &request.kind
    else {
        return Err("Pi session requires agent intent".into());
    };
    if *policy == crate::model::SessionPolicy::ReuseTask
        && !core.state.sessions.iter().any(|binding| {
            binding.session == *session
                && binding.agent == *agent
                && Some(&binding.task) == request.context.task.as_ref()
                && binding.lineage == request.lineage
        })
    {
        return Err("Pi task reuse lacks committed matching session binding".into());
    }
    let latest:Option<(String,usize)>=db.query_row("SELECT id,length(data) FROM operations WHERE json_extract(CAST(data AS TEXT),'$.pi_session.plan.session')=? ORDER BY CAST(json_extract(CAST(data AS TEXT),'$.sequence') AS INTEGER) DESC LIMIT 1",[session.as_str()],|row|Ok((row.get(0)?,row.get(1)?))).optional().map_err(|_|"Pi session index unavailable/corrupt")?;
    if let Some((id, size)) = latest {
        if size > max_bytes {
            return Err("prior Pi session record exceeds journal bound".into());
        }
        let prior = find(
            db,
            &OperationKey {
                run: request.key.run.clone(),
                operation: OperationId::new(id)?,
            },
            max_bytes,
        )?
        .ok_or("missing prior Pi session holder")?;
        prior.verify(dir, core)?;
        let lease = prior
            .pi_session
            .as_ref()
            .ok_or("Pi session index lacks binding")?;
        if *policy != crate::model::SessionPolicy::ReuseTask
            || !matches!(prior.stage, OperationStage::Completed { .. })
            || lease.checkpoint.is_none()
            || lease.witness.is_none()
            || prior.sequence >= record.sequence
            || persisted_visit(dir, core, &prior.binding)?.status != VisitStatus::Completed
        {
            return Err("Pi session is busy, unsettled, unsealed or not reusable".into());
        }
        lease.plan.verify(dir, request, &record.launch)?;
        return Ok(SessionLease {
            plan: lease.plan.clone(),
            predecessor: Some(prior.binding.key().operation.clone()),
            witness: lease.witness.clone(),
            baseline: lease.checkpoint.clone(),
            checkpoint: None,
        });
    }
    let created_at: String = db
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |row| {
            row.get(0)
        })
        .map_err(|_| "Pi session creation timestamp unavailable")?;
    Ok(SessionLease {
        plan: SessionPlan::new(dir, request, &record.launch, created_at)?,
        predecessor: None,
        witness: None,
        baseline: None,
        checkpoint: None,
    })
}
pub(crate) fn mutate(
    db: &mut Connection,
    dir: &Path,
    core: &RunView,
    registration: &mut super::journal::JournalRegistration,
    mutation: Mutation,
    faults: &FailureInjector,
) -> Result<OperationRecord> {
    let kind = mutation.kind();
    let fault = faults.take(kind);
    if fault == CommitFault::Before as u8 {
        return Err("injected failure before journal transaction".into());
    }
    let mut next_registration = registration.clone();
    let mut record = match mutation {
        Mutation::Prepare { request, launch } => {
            let binding = OperationBinding::bind(&request, &launch)?;
            if binding.epoch() != core.state.epoch {
                return Err("stale committed controller epoch".into());
            }
            let visit = persisted_visit(dir, core, &binding)?;
            if visit.started
                || visit.status != VisitStatus::Intent
                || !core.state.visits.contains_key(&visit.id)
            {
                return Err("new journal operation must match an unstarted active intent".into());
            }
            if request != expected_request(core, &visit, core.state.epoch)? {
                return Err("request differs from frozen committed intent".into());
            }
            if let Some(old) = find(db, &request.key, registration.limits.max_record_bytes)? {
                old.binding.verify(&request, &launch)?;
                if old.binding.epoch() != request.epoch {
                    return Err("claim the replacement epoch before attachment".into());
                }
                return Ok(old);
            }
            if registration.operation_count >= registration.limits.max_operations as u64 {
                return Err("journal operation capacity exhausted".into());
            }
            next_registration.operation_count = registration
                .operation_count
                .checked_add(1)
                .ok_or("journal sequence exhausted")?;
            OperationRecord {
                version: 1,
                sequence: next_registration.operation_count,
                revision: 0,
                binding,
                launch,
                scope: None,
                native: None,
                completion_proof: None,
                stop_proof: None,
                prior_attempts: vec![],
                initial_input: None,
                continuations: Vec::new(),
                pi_session: None,
                stage: OperationStage::Prepared,
            }
        }
        Mutation::ReportInput {
            key,
            identity,
            state,
        } => {
            let mut old = find(db, &key, registration.limits.max_record_bytes)?
                .ok_or("native fact lacks admitted input")?;
            old.verify(dir, core)?;
            let completed = matches!(old.stage, OperationStage::Completed { .. });
            let input = old
                .current_input_slot()
                .as_mut()
                .ok_or("native fact lacks input admission")?;
            if input.identity() != identity {
                return Err("native input fact belongs to a different generation/payload".into());
            }
            let previous = input.clone();
            if let Some(state) = state {
                input.transition(state)?;
            } else {
                input.observed = true;
            }
            if completed {
                if previous != *input {
                    return Err("completed input facts are immutable".into());
                }
                return Ok(old);
            }
            old
        }
        Mutation::ClaimCurrent { key, epoch } => {
            if epoch != core.state.epoch {
                return Err("stale committed controller epoch".into());
            }
            let mut old = find(db, &key, registration.limits.max_record_bytes)?
                .ok_or("cannot claim unknown operation")?;
            old.verify(dir, core)?;
            if old.binding.epoch() == epoch {
                return Ok(old);
            }
            let request =
                expected_request(core, &persisted_visit(dir, core, &old.binding)?, epoch)?;
            old.binding = old.binding.reattach(&request, &old.launch)?;
            old
        }
        Mutation::Claim { request, launch } => {
            if request.epoch != core.state.epoch {
                return Err("stale committed controller epoch".into());
            }
            let mut old = find(db, &request.key, registration.limits.max_record_bytes)?
                .ok_or("cannot claim an unknown journal operation")?;
            old.binding = old.binding.reattach(&request, &launch)?;
            old
        }
        action => {
            let (key, epoch) = match &action {
                Mutation::Admit { key, epoch, .. }
                | Mutation::Accepted { key, epoch, .. }
                | Mutation::Continue { key, epoch, .. }
                | Mutation::Unknown { key, epoch, .. }
                | Mutation::Complete { key, epoch, .. }
                | Mutation::Acknowledge { key, epoch, .. }
                | Mutation::Stopped { key, epoch, .. }
                | Mutation::InputAdmit { key, epoch, .. }
                | Mutation::InputStatus { key, epoch, .. }
                | Mutation::InputObserved { key, epoch, .. }
                | Mutation::PiSessionReserve { key, epoch, .. }
                | Mutation::PiSessionReady { key, epoch, .. }
                | Mutation::PiSessionCheckpoint { key, epoch, .. } => (key, *epoch),
                _ => unreachable!(),
            };
            let mut old = find(db, key, registration.limits.max_record_bytes)?
                .ok_or("unknown journal operation")?;
            if key.run != core.header.run
                || epoch != core.state.epoch
                || epoch != old.binding.epoch()
            {
                return Err("stale journal operation epoch".into());
            }
            old.verify(dir, core)?;
            match action {
                Mutation::PiSessionReserve { .. } => {
                    if old.pi_session.is_some() {
                        return Ok(old);
                    }
                    if old.stage != OperationStage::Prepared {
                        return Err("Pi session must be reserved before native admission".into());
                    }
                    let request =
                        expected_request(core, &persisted_visit(dir, core, &old.binding)?, epoch)?;
                    old.pi_session = Some(reserve_pi_session(
                        db,
                        dir,
                        core,
                        &old,
                        &request,
                        registration.limits.max_record_bytes,
                    )?);
                }
                Mutation::PiSessionReady {
                    revision, witness, ..
                } => {
                    if old.revision != revision || old.stage != OperationStage::Prepared {
                        return Err("stale or already admitted Pi session preparation".into());
                    }
                    let session = old.pi_session.as_mut().ok_or("Pi session not reserved")?;
                    if session
                        .witness
                        .as_ref()
                        .is_some_and(|known| known != &witness)
                    {
                        return Err("Pi session filesystem identity changed".into());
                    }
                    session.witness = Some(witness);
                }
                Mutation::PiSessionCheckpoint { revision, seal, .. } => {
                    if old.revision != revision
                        || !matches!(
                            old.stage,
                            OperationStage::Completed { .. } | OperationStage::Quiescent { .. }
                        )
                    {
                        return Err(
                            "Pi history seal lacks current quiescent operation evidence".into()
                        );
                    }
                    let session = old.pi_session.as_mut().ok_or("Pi session not reserved")?;
                    if session.witness.is_none()
                        || session
                            .checkpoint
                            .as_ref()
                            .is_some_and(|known| known != &seal)
                    {
                        return Err("Pi history seal changed or lacks filesystem identity".into());
                    }
                    session.checkpoint = Some(seal);
                }
                Mutation::Admit { scope, .. } => {
                    if super::pi::profile::managed_profile(&old.launch.profile)
                        && old
                            .pi_session
                            .as_ref()
                            .is_none_or(|session| session.witness.is_none())
                    {
                        return Err("Pi admission requires durably prepared owned session".into());
                    }
                    if !matches!(
                        old.stage,
                        OperationStage::Prepared | OperationStage::ProvenUnstarted
                    ) {
                        return Err(
                            "operation already admitted; inspect instead of retrying".into()
                        );
                    }
                    scope.verify(&old.binding)?;
                    if old.stage == OperationStage::ProvenUnstarted {
                        if old.scope.as_ref() == Some(&scope)
                            || old.prior_attempts.iter().any(|p| p.scope.scope == scope)
                            || old.prior_attempts.len() >= 32
                        {
                            return Err("new fenced admission scope required or admission history exhausted".into());
                        }
                        old.prior_attempts.push(
                            old.stop_proof
                                .take()
                                .ok_or("missing prior admission proof")?,
                        );
                    }
                    old.scope = Some(scope);
                    old.stage = OperationStage::Admitting;
                }
                Mutation::Continue {
                    revision, scope, ..
                } => {
                    if old.revision != revision
                        || old.stage != (OperationStage::Quiescent { continuable: true })
                        || old.continuations.len() >= 32
                    {
                        return Err("continuation requires current joint resumability proof and bounded history".into());
                    }
                    let input = old
                        .current_input()
                        .ok_or("continuation lacks original input")?;
                    if !super::pi::continuation::accepted(input) {
                        return Err("ambiguous input cannot authorize continuation".into());
                    }
                    scope.verify(&old.binding)?;
                    if old.scope.as_ref() == Some(&scope)
                        || old
                            .continuations
                            .iter()
                            .any(|attempt| attempt.predecessor.scope.scope == scope)
                    {
                        return Err("fresh continuation scope required".into());
                    }
                    let session = old
                        .pi_session
                        .as_mut()
                        .ok_or("continuation requires owned Pi session")?;
                    let history = session
                        .checkpoint
                        .take()
                        .ok_or("continuation requires sealed surviving input history")?;
                    if history.entries == 0 || history.leaf.is_none() {
                        return Err("header-only history cannot authorize continuation".into());
                    }
                    let predecessor = old
                        .stop_proof
                        .take()
                        .ok_or("continuation lacks stop proof")?;
                    if predecessor.disposition(&old)? != Some(true) {
                        return Err("continuation lacks matching original stop proof".into());
                    }
                    old.continuations
                        .push(super::pi::continuation::ContinuationAttempt {
                            version: 1,
                            predecessor,
                            history,
                            input: None,
                        });
                    old.version = 2;
                    old.scope = Some(scope);
                    old.native = None;
                    old.stage = OperationStage::Admitting;
                }
                Mutation::Accepted { native, .. } => {
                    if !matches!(
                        old.stage,
                        OperationStage::Admitting
                            | OperationStage::Running
                            | OperationStage::Unknown { .. }
                    ) {
                        return Err("native acceptance does not match admission".into());
                    }
                    native.verify(&old.binding)?;
                    if old.scope.as_ref() != Some(&native.scope)
                        || old
                            .native
                            .as_ref()
                            .is_some_and(|prior| !native.extends(prior))
                    {
                        return Err("native process/session/scope identity changed".into());
                    }
                    old.native = Some(native);
                    old.stage = OperationStage::Running;
                }
                Mutation::InputAdmit { input, .. } => {
                    if old.current_input().is_some()
                        || !matches!(old.stage, OperationStage::Running)
                        || input.state != InputState::Admitting
                        || input.observed
                    {
                        return Err(
                            "native initial input already admitted or operation not ready".into(),
                        );
                    }
                    input.verify(&old.binding)?;
                    if old
                        .continuations
                        .last()
                        .is_some_and(|attempt| input.history_cursor != attempt.history.leaf)
                    {
                        return Err("continuation input changed sealed history cursor".into());
                    }
                    let native = old.native.as_ref().ok_or("input lacks native binding")?;
                    if native.scope != input.scope
                        || native.request_reference.as_deref() != Some(input.reference.as_str())
                        || native.session.is_none()
                        || native.session_file.is_none()
                    {
                        return Err("input does not match owned native session/reference".into());
                    }
                    *old.current_input_slot() = Some(input);
                }
                Mutation::InputStatus {
                    reference,
                    scope,
                    state,
                    ..
                } => {
                    if matches!(old.stage, OperationStage::Completed { .. }) {
                        return Err("completed input facts are immutable".into());
                    }
                    let input = old
                        .current_input_slot()
                        .as_mut()
                        .ok_or("native input not admitted")?;
                    if input.reference != reference || input.scope != scope {
                        return Err("foreign native input disposition".into());
                    }
                    input.transition(state)?;
                }
                Mutation::InputObserved {
                    reference, scope, ..
                } => {
                    if matches!(old.stage, OperationStage::Completed { .. }) {
                        return Err("completed input facts are immutable".into());
                    }
                    let input = old
                        .current_input_slot()
                        .as_mut()
                        .ok_or("native input not admitted")?;
                    if input.reference != reference || input.scope != scope {
                        return Err("foreign native input observation".into());
                    }
                    input.observed = true;
                }
                Mutation::Complete {
                    completion, proof, ..
                } => {
                    if let OperationStage::Completed {
                        completion: prior, ..
                    } = &old.stage
                    {
                        if prior != &completion {
                            return Err("conflicting immutable completion".into());
                        }
                        proof.verify(&old, &completion)?;
                        return Ok(old);
                    }
                    if matches!(
                        old.stage,
                        OperationStage::Prepared
                            | OperationStage::ProvenUnstarted
                            | OperationStage::Quiescent { .. }
                    ) {
                        return Err("completion lacks active attributable admission".into());
                    }
                    proof.verify(&old, &completion)?;
                    old.completion_proof = Some(proof);
                    old.stage = OperationStage::Completed {
                        completion,
                        acknowledged_revision: None,
                    };
                }
                Mutation::Stopped { proof, .. } => {
                    if matches!(old.stage, OperationStage::Completed { .. }) {
                        return Err("completed evidence is immutable".into());
                    }
                    let disposition = proof.disposition(&old)?;
                    if disposition.is_none() && persisted_visit(dir, core, &old.binding)?.started {
                        return Err("never-started proof contradicts committed start".into());
                    }
                    old.stop_proof = Some(proof);
                    old.stage = match disposition {
                        Some(continuable) => OperationStage::Quiescent { continuable },
                        None => OperationStage::ProvenUnstarted,
                    };
                }
                Mutation::Acknowledge {
                    acknowledgement, ..
                } => {
                    let OperationStage::Completed {
                        completion,
                        acknowledged_revision,
                    } = &old.stage
                    else {
                        return Err("cannot acknowledge an uncompleted operation".into());
                    };
                    let visit = persisted_visit(dir, core, &old.binding)?;
                    if acknowledgement.revision == 0
                        || acknowledgement.revision > core.state.revision
                        || visit.completion.as_ref() != Some(completion)
                        || visit.status != VisitStatus::Completed
                    {
                        return Err("runner receipt is not durably committed".into());
                    }
                    if acknowledged_revision.is_some() {
                        return Ok(old);
                    }
                    old.stage = OperationStage::Completed {
                        completion: completion.clone(),
                        acknowledged_revision: Some(acknowledgement.revision),
                    };
                }
                Mutation::Unknown { reason, .. } => {
                    if matches!(old.stage, OperationStage::Completed { .. }) {
                        return Err("completed evidence is immutable".into());
                    }
                    old.stage = OperationStage::Unknown { reason };
                }
                _ => unreachable!(),
            };
            old
        }
    };
    record.revision = record
        .revision
        .checked_add(1)
        .ok_or("operation revision exhausted")?;
    record.verify(dir, core)?;
    let bytes = run_store::encode(&record)?;
    if bytes.len() > registration.limits.max_record_bytes {
        return Err("journal operation record exceeds size bound".into());
    }
    let tx = db.transaction().map_err(|e| e.to_string())?;
    tx.execute("INSERT INTO operations(id,data) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",rusqlite::params![record.binding.key().operation.as_str(),bytes]).map_err(|e|e.to_string())?;
    tx.execute(
        "UPDATE registration SET data=? WHERE id=1",
        [run_store::encode(&next_registration)?],
    )
    .map_err(|e| e.to_string())?;
    if fault == CommitFault::During as u8 {
        return Err("injected failure during journal transaction; rolled back".into());
    }
    tx.commit().map_err(|e| e.to_string())?;
    *registration = next_registration;
    if fault == CommitFault::AfterCommit as u8 {
        return Err("injected lost journal acknowledgement; inspect durable evidence".into());
    }
    Ok(record)
}
