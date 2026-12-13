//! Durable, owned Pi session plans and bounded private history. A session file is
//! data, NEVER evidence that a workflow operation completed or may be replayed.
use super::profile::{NATIVE_VERSION, PiLayout, SessionExpectation, managed_profile};
use crate::{
    adapters::{
        contracts::*,
        journal::AdapterJournal,
        ledger::{OperationRecord, OperationStage},
    },
    model::SessionPolicy,
    run_store,
    runner::{ports::*, records::*},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
#[cfg(unix)]
mod files;
pub const SESSION_DIRECTORY: &str = "pi-sessions-v1";
pub(crate) async fn install_access(
    record: OperationRecord,
    lease: super::oauth::AccessLease,
    guard: tokio::sync::OwnedMutexGuard<()>,
) -> Result<()> {
    #[cfg(unix)]
    {
        tokio::task::spawn_blocking(move || {
            let result = files::install_access(&record, lease);
            drop(guard);
            result
        })
        .await
        .map_err(|_| "private auth worker failed")?
    }
    #[cfg(not(unix))]
    {
        let _ = (record, lease, guard);
        Err("private auth backend unavailable".into())
    }
}
pub(crate) async fn scrub_access(
    record: OperationRecord,
    guard: tokio::sync::OwnedMutexGuard<()>,
) -> Result<()> {
    #[cfg(unix)]
    {
        tokio::task::spawn_blocking(move || {
            let result = files::scrub_access(&record);
            drop(guard);
            result
        })
        .await
        .map_err(|_| "private auth cleanup worker failed")?
    }
    #[cfg(not(unix))]
    {
        let _ = (record, guard);
        Err("private auth backend unavailable".into())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionPlan {
    pub version: u32,
    pub run: RunId,
    pub session: SessionId,
    pub agent: String,
    pub policy: SessionPolicy,
    pub context: VisitContext,
    pub lineage: Vec<Branch>,
    pub launch_digest: Sha256Digest,
    pub native_id: String,
    pub root: PathBuf,
    pub created_at: String,
}
impl SessionPlan {
    pub(crate) fn new(
        dir: &Path,
        request: &DispatchRequest,
        launch: &LaunchBinding,
        created_at: String,
    ) -> Result<Self> {
        let RequestKind::Agent {
            agent,
            harness,
            policy,
            session,
            ..
        } = &request.kind
        else {
            return Err("Pi session requires agent intent".into());
        };
        if harness != "pi"
            || launch.adapter != "pi"
            || !managed_profile(&launch.profile)
            || launch.model.is_none()
            || launch.executable.version != NATIVE_VERSION
            || (*policy == SessionPolicy::ReuseTask && request.context.task.is_none())
        {
            return Err("unsupported Pi session profile/context".into());
        }
        let digest = Sha256Digest::bytes(&run_store::encode(&(&request.key.run, session))?);
        Ok(Self {
            version: 1,
            run: request.key.run.clone(),
            session: session.clone(),
            agent: agent.clone(),
            policy: *policy,
            context: request.context.clone(),
            lineage: request.lineage.clone(),
            launch_digest: launch.digest()?,
            native_id: format!("adm-{}", digest.as_str()),
            root: dir.join(SESSION_DIRECTORY).join(digest.as_str()),
            created_at,
        })
    }
    pub fn layout(&self) -> PiLayout {
        PiLayout {
            root: self.root.clone(),
            agent: self.root.join("agent"),
            sessions: self.root.join("sessions"),
            home: self.root.join("home"),
        }
    }
    pub fn file(&self) -> PathBuf {
        self.layout().sessions.join("session.jsonl")
    }
    pub fn expectation(&self, launch: &LaunchBinding) -> Result<SessionExpectation> {
        if launch.digest()? != self.launch_digest {
            return Err("Pi session launch authority changed".into());
        }
        Ok(SessionExpectation {
            id: self.native_id.clone(),
            directory: self.layout().sessions,
            file: Some(self.file()),
            model: launch.model.clone().ok_or("Pi session lacks model")?,
        })
    }
    pub(crate) fn header(&self, launch: &LaunchBinding) -> serde_json::Value {
        serde_json::json!({"type":"session","version":3,"id":self.native_id,"timestamp":self.created_at,"cwd":launch.directory.path})
    }
    pub(crate) fn verify(
        &self,
        dir: &Path,
        request: &DispatchRequest,
        launch: &LaunchBinding,
    ) -> Result<()> {
        let expected = Self::new(dir, request, launch, self.created_at.clone())?;
        let stamp = self.created_at.as_bytes();
        let valid_stamp = stamp.len() == 24
            && stamp.iter().enumerate().all(|(i, byte)| match i {
                4 | 7 => *byte == b'-',
                10 => *byte == b'T',
                13 | 16 => *byte == b':',
                19 => *byte == b'.',
                23 => *byte == b'Z',
                _ => byte.is_ascii_digit(),
            });
        if self != &expected || !valid_stamp {
            return Err("Pi session plan differs from frozen run/session/authority".into());
        }
        self.layout().validate()?;
        super::profile::validate_session_id(&self.native_id)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
    pub birth_nanos: u128,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionWitness {
    pub root: FileIdentity,
    pub agent: FileIdentity,
    pub home: FileIdentity,
    pub sessions: FileIdentity,
    pub file: FileIdentity,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySeal {
    pub bytes: u64,
    pub digest: Sha256Digest,
    pub entries: u64,
    pub leaf: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionLease {
    pub plan: SessionPlan,
    pub predecessor: Option<OperationId>,
    pub witness: Option<SessionWitness>,
    pub baseline: Option<HistorySeal>,
    pub checkpoint: Option<HistorySeal>,
}
impl SessionLease {
    pub(crate) fn verify(
        &self,
        dir: &Path,
        request: &DispatchRequest,
        launch: &LaunchBinding,
    ) -> Result<()> {
        self.plan.verify(dir, request, launch)?;
        if self.predecessor.as_ref() == Some(&request.key.operation)
            || (self.predecessor.is_some()
                && (self.plan.policy != SessionPolicy::ReuseTask
                    || self.baseline.is_none()
                    || self.witness.is_none()))
            || (self.checkpoint.is_some() && self.witness.is_none())
        {
            return Err("invalid Pi session lease/provenance".into());
        }
        if let Some(witness) = &self.witness {
            for id in [
                &witness.root,
                &witness.agent,
                &witness.home,
                &witness.sessions,
                &witness.file,
            ] {
                if id.inode == 0 || id.birth_nanos == 0 {
                    return Err("Pi session lacks filesystem generation proof".into());
                }
            }
        }
        for seal in [&self.baseline, &self.checkpoint].into_iter().flatten() {
            if seal.bytes == 0
                || seal.bytes > HistoryLimits::default().bytes as u64
                || seal.entries > HistoryLimits::default().entries as u64
                || seal
                    .leaf
                    .as_ref()
                    .is_some_and(|id| id.is_empty() || id.len() > 1024)
            {
                return Err("invalid Pi session history seal".into());
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct HistoryLimits {
    pub bytes: usize,
    pub record_bytes: usize,
    pub entries: usize,
    pub id_bytes: usize,
}
impl Default for HistoryLimits {
    fn default() -> Self {
        Self {
            bytes: 64 * 1024 * 1024,
            record_bytes: 1024 * 1024,
            entries: 100_000,
            id_bytes: 4 * 1024 * 1024,
        }
    }
}
impl HistoryLimits {
    pub fn validate(&self) -> Result<()> {
        let max = Self::default();
        if self.bytes == 0
            || self.record_bytes == 0
            || self.entries == 0
            || self.id_bytes == 0
            || self.bytes > max.bytes
            || self.record_bytes > max.record_bytes
            || self.entries > max.entries
            || self.id_bytes > max.id_bytes
        {
            return Err("invalid Pi session history bounds".into());
        }
        Ok(())
    }
}
/// Creates only a wholly new private layout. An incomplete existing layout is
/// refused, not repaired. Filesystem work runs outside the journal/controller.
pub async fn prepare(
    journal: Arc<AdapterJournal>,
    key: OperationKey,
    epoch: u64,
) -> Result<OperationRecord> {
    let record = journal.reserve_pi_session(key.clone(), epoch).await?;
    let lease = record
        .pi_session
        .clone()
        .ok_or("missing Pi session reservation")?;
    let launch = record.launch.clone();
    let unadmitted = matches!(
        record.stage,
        OperationStage::Prepared | OperationStage::ProvenUnstarted
    ) || (!record.continuations.is_empty()
        && record.current_input().is_none()
        && record.native.is_none());
    let baseline = record.history_baseline().cloned();
    #[cfg(not(unix))]
    {
        let _ = (lease, launch, unadmitted, baseline);
        Err("secure Pi session files unavailable on this host".into())
    }
    #[cfg(unix)]
    {
        let witness = tokio::task::spawn_blocking(move || {
            if let Some(witness) = &lease.witness {
                let seal = files::verify(
                    &lease.plan,
                    &launch,
                    witness,
                    baseline.as_ref(),
                    &HistoryLimits::default(),
                )?;
                if lease
                    .checkpoint
                    .as_ref()
                    .is_some_and(|known| known != &seal)
                    || (unadmitted && baseline.as_ref().is_some_and(|known| known != &seal))
                    || (unadmitted && baseline.is_none() && seal.entries != 0)
                {
                    return Err("unattributed changes to idle Pi session history".into());
                }
                Ok(witness.clone())
            } else {
                files::create(&lease.plan, &launch)
            }
        })
        .await
        .map_err(|_| "Pi session preparation worker failed")??;
        if record.pi_session.as_ref().unwrap().witness.is_some() {
            return Ok(record);
        }
        journal
            .ready_pi_session(key, epoch, record.revision, witness)
            .await
    }
}
/// Read-only identity/header/strict-JSONL/prefix verification. This cannot admit
/// work or infer completion, suspension, or even current native activity.
pub async fn inspect_history(
    record: &OperationRecord,
    limits: HistoryLimits,
) -> Result<HistorySeal> {
    limits.validate()?;
    let lease = record
        .pi_session
        .clone()
        .ok_or("Pi session is not reserved")?;
    let witness = lease
        .witness
        .clone()
        .ok_or("Pi session was not durably prepared")?;
    let launch = record.launch.clone();
    let baseline = record.history_baseline().cloned();
    #[cfg(not(unix))]
    {
        let _ = (lease, witness, launch, baseline);
        Err("secure Pi session files unavailable on this host".into())
    }
    #[cfg(unix)]
    {
        tokio::task::spawn_blocking(move || {
            let seal = files::verify(&lease.plan, &launch, &witness, baseline.as_ref(), &limits)?;
            if lease
                .checkpoint
                .as_ref()
                .is_some_and(|known| known != &seal)
            {
                return Err("sealed Pi session history changed after quiescence".into());
            }
            Ok(seal)
        })
        .await
        .map_err(|_| "Pi session history worker failed")?
    }
}
/// Positive retained-input data proof, NOT proof of suspension/completion. The
/// recorded accepted user frame must be an ancestor in the restored branch; mere
/// file existence, a header, prior-visit output or an unrelated branch is refused.
pub async fn inspect_retained_input(record: &OperationRecord) -> Result<HistorySeal> {
    let input = record
        .current_input()
        .filter(|input| super::continuation::accepted(input))
        .cloned()
        .ok_or("Pi continuation lacks known accepted/observed input")?;
    let lease = record
        .pi_session
        .clone()
        .ok_or("Pi continuation lacks owned session")?;
    let witness = lease
        .witness
        .clone()
        .ok_or("Pi continuation lacks owned session witness")?;
    let launch = record.launch.clone();
    let baseline = record.history_baseline().cloned();
    #[cfg(not(unix))]
    {
        let _ = (input, lease, witness, launch, baseline);
        Err("secure Pi session history unavailable".into())
    }
    #[cfg(unix)]
    {
        tokio::task::spawn_blocking(move || {
            let seal = files::verify_with_input(
                &lease.plan,
                &launch,
                &witness,
                baseline.as_ref(),
                &HistoryLimits::default(),
                Some(&input),
            )?;
            if lease
                .checkpoint
                .as_ref()
                .is_some_and(|known| known != &seal)
            {
                return Err("sealed continuation history changed".into());
            }
            Ok(seal)
        })
        .await
        .map_err(|_| "Pi retained input worker failed")?
    }
}
/// Checkpoint private history only after independent terminal/quiescent evidence.
/// A stale snapshot cannot seal a different generation or active operation.
pub async fn checkpoint(
    journal: Arc<AdapterJournal>,
    record: OperationRecord,
) -> Result<OperationRecord> {
    if !matches!(
        record.stage,
        OperationStage::Completed { .. } | OperationStage::Quiescent { .. }
    ) {
        return Err("Pi history checkpoint requires independent quiescence proof".into());
    }
    let seal = inspect_history(&record, HistoryLimits::default()).await?;
    journal
        .checkpoint_pi_session(
            record.binding.key().clone(),
            record.binding.epoch(),
            record.revision,
            seal,
        )
        .await
}
