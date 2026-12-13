//! Independently versioned live-operation evidence storage. Explicit creation only
//! on a pristine run; reopening never creates replacement evidence. A native thread
//! owns the SQLite connection and OS lock, not Tokio's finite blocking pool.
use super::{
    contracts::{LaunchBinding, Sha256Digest},
    ledger::{self, Mutation, NativeBinding, OperationRecord},
    lifecycle::StopProof,
    receipts::CompletionProof,
    scope::ScopeReference,
};
use crate::{
    run_store::{self, CURRENT_STORE_VERSION, CloseObserver, FailureInjector, RunView},
    runner::{
        ports::{Delivery, DispatchRequest, Evidence, Observation, OperationKey, ReceiptAck},
        records::{Completion, OperationId, Result, RunId, RunState, VisitStatus},
    },
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{mpsc, oneshot, watch};

const JOURNAL_VERSION: u32 = 1;
const DB: &str = "adapter.sqlite3";
const LOCK: &str = "adapter-writer.lock";
fn error(e: impl fmt::Display) -> String {
    e.to_string()
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalLimits {
    pub max_operations: usize,
    pub max_record_bytes: usize,
}
impl Default for JournalLimits {
    fn default() -> Self {
        Self {
            max_operations: 100_000,
            max_record_bytes: 1024 * 1024,
        }
    }
}
impl JournalLimits {
    pub fn validate(&self) -> Result<()> {
        if self.max_operations == 0
            || self.max_record_bytes == 0
            || self.max_operations > i64::MAX as usize
            || self.max_record_bytes > i32::MAX as usize
        {
            return Err("journal limits must be positive and representable".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalRegistration {
    pub version: u32,
    pub run: RunId,
    pub project: String,
    pub environment: String,
    pub factory_fingerprint: Sha256Digest,
    pub registered_epoch: u64,
    pub operation_count: u64,
    pub limits: JournalLimits,
}
impl JournalRegistration {
    fn verify(&self, core: &RunView) -> Result<()> {
        self.limits.validate()?;
        if self.version != JOURNAL_VERSION
            || self.run != core.header.run
            || self.project != core.header.project
            || self.environment != core.header.environment
            || self.factory_fingerprint.as_str() != core.header.fingerprint
            || self.registered_epoch == 0
            || self.registered_epoch > core.state.epoch
            || core.store_version != CURRENT_STORE_VERSION
        {
            return Err("adapter journal registration does not match the committed run".into());
        }
        Ok(())
    }
}
fn core_view(dir: &Path, run: &RunId, project: &str, environment: &str) -> Result<RunView> {
    let mut db = run_store::connection(&dir.join("run.sqlite3"), false)?;
    let tx = db.transaction().map_err(error)?;
    let view = run_store::load(&tx, run)?;
    tx.commit().map_err(error)?;
    if view.header.project != project || view.header.environment != environment {
        return Err("adapter journal project/environment mismatch".into());
    }
    if view.store_version != CURRENT_STORE_VERSION {
        return Err("live evidence requires explicit run-store migration".into());
    }
    Ok(view)
}
fn check_files(dir: &Path) -> Result<()> {
    for name in [DB, LOCK] {
        run_store::regular(&dir.join(name))?;
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let path = dir.join(format!("{DB}{suffix}"));
        if std::fs::symlink_metadata(&path).is_ok() {
            run_store::regular(&path)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in [DB, LOCK] {
            if std::fs::metadata(dir.join(name))
                .map_err(error)?
                .permissions()
                .mode()
                & 0o077
                != 0
            {
                return Err("adapter journal files must be private (mode 0600)".into());
            }
        }
    }
    Ok(())
}
fn read_registration(db: &Connection, core: &RunView) -> Result<JournalRegistration> {
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(error)?;
    if version != JOURNAL_VERSION {
        return Err("unsupported adapter-journal version".into());
    }
    let check: String = db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(error)?;
    if check != "ok" {
        return Err("adapter journal integrity check failed".into());
    }
    // Bound the allocation before fetching an untrusted BLOB.
    let size: usize = db
        .query_row(
            "SELECT length(data) FROM registration WHERE id=1",
            [],
            |r| r.get(0),
        )
        .map_err(error)?;
    if size > 64 * 1024 {
        return Err("adapter registration exceeds size bound".into());
    }
    let data: Vec<u8> = db
        .query_row("SELECT data FROM registration WHERE id=1", [], |r| r.get(0))
        .map_err(error)?;
    let registration: JournalRegistration = run_store::decode(&data)?;
    registration.verify(core)?;
    let count: u64 = db
        .query_row("SELECT COUNT(*) FROM operations", [], |r| r.get(0))
        .map_err(error)?;
    if count != registration.operation_count || count > registration.limits.max_operations as u64 {
        return Err("adapter journal operation limit exceeded".into());
    }
    Ok(registration)
}

#[derive(Debug, Clone)]
pub struct JournalSnapshot {
    pub registration: JournalRegistration,
    pub operations: std::collections::BTreeMap<OperationId, OperationRecord>,
}
fn read_snapshot(db: &Connection, dir: &Path, core: &RunView) -> Result<JournalSnapshot> {
    let tx = db.unchecked_transaction().map_err(error)?;
    let registration = read_registration(&tx, core)?;
    let mut operations = std::collections::BTreeMap::new();
    let mut sequences = std::collections::BTreeSet::new();
    {
        let mut query = tx
            .prepare("SELECT id,length(data),data FROM operations ORDER BY id")
            .map_err(error)?;
        let mut rows = query.query([]).map_err(error)?;
        while let Some(row) = rows.next().map_err(error)? {
            let id: String = row.get(0).map_err(error)?;
            let size: usize = row.get(1).map_err(error)?;
            if size > registration.limits.max_record_bytes {
                return Err("journal operation exceeds size bound".into());
            }
            let record: OperationRecord =
                run_store::decode(&row.get::<_, Vec<u8>>(2).map_err(error)?)?;
            record.verify(dir, core)?;
            if id != record.binding.key().operation.as_str()
                || record.sequence > registration.operation_count
                || !sequences.insert(record.sequence)
            {
                return Err("journal operation ledger identity/sequence mismatch".into());
            }
            operations.insert(record.binding.key().operation.clone(), record);
        }
    }
    ledger::verify_session_links(&operations)?;
    tx.commit().map_err(error)?;
    Ok(JournalSnapshot {
        registration,
        operations,
    })
}
enum Command {
    Inspect(oneshot::Sender<Result<JournalSnapshot>>),
    Mutate(Box<Mutation>, oneshot::Sender<Result<OperationRecord>>),
    Evidence(OperationKey, oneshot::Sender<Result<Evidence>>),
}
pub struct AdapterJournal {
    directory: PathBuf,
    sender: mpsc::Sender<Command>,
    closed: watch::Receiver<bool>,
    finished: oneshot::Receiver<()>,
    faults: FailureInjector,
    controller_epoch: Arc<AtomicU64>,
}
impl AdapterJournal {
    /// Highest actual run-writer epoch verified by this owned journal worker.
    /// Published before replying to reads/mutations, including stale-epoch errors.
    pub fn controller_epoch(&self) -> u64 {
        self.controller_epoch.load(Ordering::SeqCst)
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn closed(&self) -> CloseObserver {
        CloseObserver(self.closed.clone())
    }
    /// Register only on a pristine committed run, before any operation may start.
    /// If creation partially fails, the artifacts are intentionally retained and
    /// subsequent creation is refused rather than replacing uncertain evidence.
    pub async fn create(
        root: &Path,
        run: &RunId,
        project: &str,
        environment: &str,
        limits: JournalLimits,
    ) -> Result<Self> {
        limits.validate()?;
        let dir = run_store::checked_directory(root, run)?;
        let owned = dir.clone();
        let run = run.clone();
        let project = project.to_owned();
        let environment = environment.to_owned();
        Self::worker(dir, move || {
            let core = core_view(&owned, &run, &project, &environment)?;
            let initial = RunState::initial(&core.header)?;
            let history_count: u64 = run_store::connection(&owned.join("run.sqlite3"), false)?
                .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
                .map_err(error)?;
            if history_count != 0
                || core.state.next_sequence != initial.next_sequence
                || !core.state.visits.is_empty()
                || !core.state.rounds.is_empty()
                || !core.state.questions.is_empty()
                || !core.state.sessions.is_empty()
                || !core.state.counters.is_empty()
                || core.state.tokens != initial.tokens
            {
                return Err(
                    "cannot register live evidence over an already advanced or fake run".into(),
                );
            }
            let lock = run_store::new_private_file(&owned.join(LOCK))?;
            lock.try_lock().map_err(error)?;
            drop(run_store::new_private_file(&owned.join(DB))?);
            let mut db = run_store::connection(&owned.join(DB), true)?;
            db.pragma_update(None, "journal_mode", "WAL")
                .map_err(error)?;
            let registration = JournalRegistration {
                version: JOURNAL_VERSION,
                run,
                project,
                environment,
                factory_fingerprint: Sha256Digest::try_from(core.header.fingerprint.clone())?,
                registered_epoch: core.state.epoch,
                operation_count: 0,
                limits,
            };
            registration.verify(&core)?;
            let tx = db.transaction().map_err(error)?;
            tx.execute_batch(
                "PRAGMA user_version=1;
                CREATE TABLE registration(id INTEGER PRIMARY KEY CHECK(id=1),data BLOB NOT NULL);
                CREATE TABLE operations(id TEXT PRIMARY KEY,data BLOB NOT NULL);
                CREATE INDEX operations_pi_session ON operations(json_extract(CAST(data AS TEXT),'$.pi_session.plan.session'),CAST(json_extract(CAST(data AS TEXT),'$.sequence') AS INTEGER));",
            )
            .map_err(error)?;
            tx.execute(
                "INSERT INTO registration VALUES(1,?)",
                [run_store::encode(&registration)?],
            )
            .map_err(error)?;
            tx.commit().map_err(error)?;
            Ok((db, lock, core))
        })
        .await
    }
    pub async fn open(root: &Path, run: &RunId, project: &str, environment: &str) -> Result<Self> {
        let dir = run_store::checked_directory(root, run)?;
        check_files(&dir)?;
        let owned = dir.clone();
        let run = run.clone();
        let project = project.to_owned();
        let environment = environment.to_owned();
        Self::worker(dir, move || {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .open(owned.join(LOCK))
                .map_err(error)?;
            lock.try_lock()
                .map_err(|e| format!("adapter journal already has a local writer: {e}"))?;
            let core = core_view(&owned, &run, &project, &environment)?;
            let reader = run_store::connection(&owned.join(DB), false)?;
            read_snapshot(&reader, &owned, &core)?;
            drop(reader);
            let db = run_store::connection(&owned.join(DB), true)?;
            Ok((db, lock, core))
        })
        .await
    }
    async fn worker(
        dir: PathBuf,
        initialize: impl FnOnce() -> Result<(Connection, File, RunView)> + Send + 'static,
    ) -> Result<Self> {
        let (sender, mut receiver) = mpsc::channel(1);
        let (ready, response) = oneshot::channel();
        let (completed, finished) = oneshot::channel();
        let (close_tx, closed) = watch::channel(false);
        let faults = FailureInjector::default();
        let worker_faults = faults.clone();
        let controller_epoch = Arc::new(AtomicU64::new(0));
        let worker_epoch = controller_epoch.clone();
        let owned = dir.clone();
        std::thread::Builder::new()
            .name("adm-adapter-journal".into())
            .spawn(move || {
                let (mut db, lock, core) = match initialize() {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                match read_snapshot(&db, &owned, &core) {
                    Ok(_) => {
                        worker_epoch.store(core.state.epoch, Ordering::SeqCst);
                        if ready.send(Ok(())).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                }
                while let Some(command) = receiver.blocking_recv() {
                    let current = core_view(
                        &owned,
                        &core.header.run,
                        &core.header.project,
                        &core.header.environment,
                    )
                    .and_then(|view| {
                        worker_epoch.fetch_max(view.state.epoch, Ordering::SeqCst);
                        read_snapshot(&db, &owned, &view).map(|snapshot| (view, snapshot))
                    });
                    match command {
                        Command::Inspect(reply) => {
                            let _ = reply.send(current.map(|(_, snapshot)| snapshot));
                        }
                        Command::Mutate(mutation, reply) => {
                            let result = current.and_then(|(view, mut snapshot)| {
                                ledger::mutate(
                                    &mut db,
                                    &owned,
                                    &view,
                                    &mut snapshot.registration,
                                    *mutation,
                                    &worker_faults,
                                )
                            });
                            let _ = reply.send(result);
                        }
                        Command::Evidence(key, reply) => {
                            let result = current.map(|(view, snapshot)| {
                                if key.run != view.header.run {
                                    return Evidence::Unknown(
                                        "operation belongs to another run".into(),
                                    );
                                }
                                if let Some(record) = snapshot.operations.get(&key.operation) {
                                    return record.evidence();
                                }
                                if view.state.visits.values().any(|v| {
                                    v.operation.as_ref() == Some(&key.operation)
                                        && v.status == VisitStatus::Intent
                                        && !v.started
                                }) {
                                    Evidence::NeverStarted
                                } else {
                                    Evidence::Unknown(
                                        "no authoritative unstarted committed intent for this key"
                                            .into(),
                                    )
                                }
                            });
                            let _ = reply.send(result);
                        }
                    }
                }
                drop(db);
                drop(lock);
                close_tx.send_replace(true);
                let _ = completed.send(());
            })
            .map_err(error)?;
        response.await.map_err(error)??;
        Ok(Self {
            directory: dir,
            sender,
            closed,
            finished,
            faults,
            controller_epoch,
        })
    }
    /// Explicit read-only evidence inspection. No writer acquisition, creation,
    /// migration, dispatch, credential resolution or backend reconciliation.
    pub async fn inspect_registration(
        root: &Path,
        run: &RunId,
        project: &str,
        environment: &str,
    ) -> Result<JournalRegistration> {
        let dir = run_store::checked_directory(root, run)?;
        check_files(&dir)?;
        let run = run.clone();
        let project = project.to_owned();
        let environment = environment.to_owned();
        tokio::task::spawn_blocking(move || {
            let core = core_view(&dir, &run, &project, &environment)?;
            let db = run_store::connection(&dir.join(DB), false)?;
            Ok(read_snapshot(&db, &dir, &core)?.registration)
        })
        .await
        .map_err(error)?
    }
    pub fn failure_injector(&self) -> FailureInjector {
        self.faults.clone()
    }
    pub async fn snapshot(&self) -> Result<JournalSnapshot> {
        let (reply, receive) = oneshot::channel();
        self.sender
            .send(Command::Inspect(reply))
            .await
            .map_err(error)?;
        receive.await.map_err(error)?
    }
    pub async fn registration(&self) -> Result<JournalRegistration> {
        Ok(self.snapshot().await?.registration)
    }
    async fn mutate(&self, mutation: Mutation) -> Result<OperationRecord> {
        let (reply, receive) = oneshot::channel();
        self.sender
            .send(Command::Mutate(Box::new(mutation), reply))
            .await
            .map_err(error)?;
        receive.await.map_err(error)?
    }
    pub async fn prepare(
        &self,
        request: DispatchRequest,
        launch: LaunchBinding,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Prepare { request, launch }).await
    }
    pub async fn claim(
        &self,
        request: DispatchRequest,
        launch: LaunchBinding,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Claim { request, launch }).await
    }
    pub async fn admit(
        &self,
        key: OperationKey,
        epoch: u64,
        scope: ScopeReference,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Admit { key, epoch, scope }).await
    }
    pub async fn claim_current(&self, key: OperationKey, epoch: u64) -> Result<OperationRecord> {
        self.mutate(Mutation::ClaimCurrent { key, epoch }).await
    }
    pub async fn admit_continuation(
        &self,
        key: OperationKey,
        epoch: u64,
        revision: u64,
        scope: ScopeReference,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Continue {
            key,
            epoch,
            revision,
            scope,
        })
        .await
    }
    pub async fn accepted(
        &self,
        key: OperationKey,
        epoch: u64,
        native: NativeBinding,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Accepted { key, epoch, native }).await
    }
    pub async fn reserve_pi_session(
        &self,
        key: OperationKey,
        epoch: u64,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::PiSessionReserve { key, epoch }).await
    }
    pub async fn ready_pi_session(
        &self,
        key: OperationKey,
        epoch: u64,
        revision: u64,
        witness: super::pi::sessions::SessionWitness,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::PiSessionReady {
            key,
            epoch,
            revision,
            witness,
        })
        .await
    }
    pub async fn checkpoint_pi_session(
        &self,
        key: OperationKey,
        epoch: u64,
        revision: u64,
        seal: super::pi::sessions::HistorySeal,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::PiSessionCheckpoint {
            key,
            epoch,
            revision,
            seal,
        })
        .await
    }
    pub async fn admit_input(
        &self,
        key: OperationKey,
        epoch: u64,
        input: super::inputs::NativeInput,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::InputAdmit { key, epoch, input })
            .await
    }
    /// Owned native facts remain valid across controller replacement ONLY for
    /// this exact already-admitted scope/reference/frame digest. This cannot
    /// admit/replay input, activate work, or report facts for a newer generation.
    pub async fn report_input(
        &self,
        key: OperationKey,
        identity: super::inputs::InputIdentity,
        state: Option<super::inputs::InputState>,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::ReportInput {
            key,
            identity,
            state,
        })
        .await
    }
    pub async fn input_status(
        &self,
        key: OperationKey,
        epoch: u64,
        reference: String,
        scope: super::scope::ScopeReference,
        state: super::inputs::InputState,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::InputStatus {
            key,
            epoch,
            reference,
            scope,
            state,
        })
        .await
    }
    pub async fn input_observed(
        &self,
        key: OperationKey,
        epoch: u64,
        reference: String,
        scope: super::scope::ScopeReference,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::InputObserved {
            key,
            epoch,
            reference,
            scope,
        })
        .await
    }
    pub async fn unknown(
        &self,
        key: OperationKey,
        epoch: u64,
        reason: String,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Unknown { key, epoch, reason }).await
    }
    pub async fn stopped(
        &self,
        key: OperationKey,
        epoch: u64,
        proof: StopProof,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Stopped { key, epoch, proof }).await
    }
    pub async fn complete(
        &self,
        key: OperationKey,
        epoch: u64,
        completion: Completion,
        proof: CompletionProof,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Complete {
            key,
            epoch,
            completion,
            proof,
        })
        .await
    }
    pub async fn acknowledge(
        &self,
        key: OperationKey,
        epoch: u64,
        acknowledgement: ReceiptAck,
    ) -> Result<OperationRecord> {
        self.mutate(Mutation::Acknowledge {
            key,
            epoch,
            acknowledgement,
        })
        .await
    }
    /// Deliver only an already committed receipt. Dropping this future or losing
    /// the channel/acknowledgement leaves the receipt replayable in the journal.
    pub async fn deliver(
        &self,
        key: OperationKey,
        epoch: u64,
        events: mpsc::Sender<Delivery>,
    ) -> Result<ReceiptAck> {
        let snapshot = self.snapshot().await?;
        let record = snapshot
            .operations
            .get(&key.operation)
            .ok_or("no recorded completion")?;
        if record.binding.key() != &key || record.binding.epoch() != epoch {
            return Err("delivery operation/epoch mismatch".into());
        }
        let ledger::OperationStage::Completed {
            completion,
            acknowledged_revision,
        } = &record.stage
        else {
            return Err("completion must commit before delivery".into());
        };
        if let Some(revision) = acknowledged_revision {
            return Ok(ReceiptAck {
                revision: *revision,
                duplicate: true,
            });
        }
        let (acknowledgement, response) = oneshot::channel();
        events
            .send(Delivery {
                observation: Observation {
                    key: key.clone(),
                    visit: record.binding.visit().clone(),
                    epoch,
                    completion: completion.clone(),
                },
                acknowledgement,
            })
            .await
            .map_err(|_| "completion channel closed; receipt retained")?;
        let ack = response
            .await
            .map_err(|_| "completion acknowledgement lost; receipt retained")??;
        self.acknowledge(key, epoch, ack.clone()).await?;
        Ok(ack)
    }
    pub async fn evidence(&self, key: OperationKey) -> Result<Evidence> {
        let (reply, receive) = oneshot::channel();
        self.sender
            .send(Command::Evidence(key, reply))
            .await
            .map_err(error)?;
        receive.await.map_err(error)?
    }
    pub async fn close(self) -> Result<()> {
        let Self {
            sender, finished, ..
        } = self;
        drop(sender);
        finished.await.map_err(error)
    }
}
