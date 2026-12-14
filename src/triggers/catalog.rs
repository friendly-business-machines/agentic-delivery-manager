//! Private local activation evidence. One owned native storage thread per writer.
#[cfg(test)]
mod tests;
use super::{
    StartingContext, StartingOrigin, StartingTrigger, StopHandle, effective_backlog,
    observations::ObservationState,
};
use crate::{
    issues::IssueRef,
    model::ResolvedFactory,
    run_store::{decode, encode},
    runner::records::*,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogFault {
    BeforeCommit,
    AfterCommit,
}
#[cfg(test)]
type AcceptanceHook = Box<dyn FnOnce() + Send>;
#[derive(Clone, Default)]
pub struct CatalogFailures {
    fault: Arc<Mutex<Option<CatalogFault>>>,
    #[cfg(test)]
    before_acceptance: Arc<Mutex<Option<AcceptanceHook>>>,
}
impl CatalogFailures {
    pub fn fail_next(&self, point: CatalogFault) {
        *self.fault.lock().unwrap() = Some(point);
    }
    fn commit_acceptance(&self, tx: Transaction<'_>, stop: &StopHandle) -> Result<()> {
        #[cfg(test)]
        {
            let hook = self.before_acceptance.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        stop.commit(|| self.commit(tx))
    }
    fn commit(&self, tx: Transaction<'_>) -> Result<()> {
        let fault = self
            .fault
            .lock()
            .map_err(|_| "catalog failure control poisoned")?
            .take();
        if fault == Some(CatalogFault::BeforeCommit) {
            return Err("injected catalog failure before commit".into());
        }
        tx.commit().map_err(err)?;
        if fault == Some(CatalogFault::AfterCommit) {
            return Err("injected catalog acknowledgement loss after commit".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct CatalogLimits {
    pub observations: usize,
    pub pending: usize,
    pub snapshot_bytes: usize,
    pub rules: usize,
}
impl Default for CatalogLimits {
    fn default() -> Self {
        Self {
            observations: 10_000,
            pending: 64,
            snapshot_bytes: 128 * 1024 * 1024,
            rules: 1024,
        }
    }
}
impl CatalogLimits {
    fn validate(&self) -> Result<()> {
        if self.observations == 0
            || self.pending == 0
            || self.pending > 4096
            || self.snapshot_bytes == 0
            || self.rules == 0
            || self.rules > 4096
        {
            Err("catalog limits must be positive and bounded".into())
        } else {
            Ok(())
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    version: u32,
    namespace: String,
    project: String,
    environment: String,
    epoch: u64,
    next_activation: u64,
    fingerprint: Option<String>,
    rules: Vec<EffectiveRule>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    Workflow,
    Project,
    BuiltIn,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectiveRule {
    pub workflow: String,
    pub trigger: String,
    pub tracker: String,
    pub backlog: super::Backlog,
    pub backlog_source: SettingSource,
    pub reactivate_on_reentry: bool,
}
#[derive(Debug, Clone)]
pub struct RuleView {
    pub settings: EffectiveRule,
    pub observations: Option<ObservationState>,
    pub problem: Option<super::discovery::ScanError>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationPhase {
    Pending,
    Ready,
    Running,
    Finished,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Activation {
    pub id: String,
    pub epoch: u64,
    pub header: FrozenRun,
    pub phase: ActivationPhase,
}
impl Activation {
    pub fn starting(&self) -> &StartingContext {
        self.header
            .starting
            .as_ref()
            .expect("catalog validates starting context")
    }
    fn validate(&self) -> Result<()> {
        self.header.validate()?;
        let context = self
            .header
            .starting
            .as_ref()
            .ok_or("activation missing starting context")?;
        if self.id != context.activation || self.epoch == 0 {
            return Err("activation identity mismatch".into());
        }
        Ok(())
    }
}
/// Static, nonsecret reasons why accepted storage cannot currently recover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryBlock {
    MissingRunStore,
    UnreadableRunStore,
    FrozenInputMismatch,
    UnexpectedPendingProgress,
    MissingTerminalEvidence,
    ReconciliationRequired,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryStatus {
    /// Catalog-only inspection cannot establish run-store recovery evidence.
    NotInspected,
    /// A pending activation has no published execution yet; initialization is allowed.
    Unpublished,
    /// Storage evidence, not proof of native quiescence or permission to resume.
    Published {
        phase: Phase,
        administrative_hold: bool,
        checkpoint_uncertainty: bool,
    },
    Blocked(RecoveryBlock),
}
#[derive(Debug, Clone)]
pub struct ActivationSummary {
    pub id: String,
    pub run: RunId,
    pub workflow: String,
    pub trigger: String,
    pub origin: StartingOrigin,
    pub phase: ActivationPhase,
    pub recovery: RecoveryStatus,
}
#[derive(Debug, Clone)]
pub struct CatalogView {
    pub project: String,
    pub environment: String,
    pub epoch: u64,
    pub activations: Vec<ActivationSummary>,
    pub rules: Vec<RuleView>,
    pub has_more_activations: bool,
    pub has_more_rules: bool,
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;
pub struct Catalog {
    root: PathBuf,
    project: String,
    environment: String,
    limits: CatalogLimits,
    jobs: mpsc::Sender<Job>,
    finished: oneshot::Receiver<()>,
    faults: CatalogFailures,
    stop: StopHandle,
}
fn err(value: impl std::fmt::Display) -> String {
    value.to_string()
}
fn metadata(db: &Connection) -> Result<Metadata> {
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(err)?;
    if version != 1 {
        return Err("unsupported trigger catalog version".into());
    }
    let bytes: Vec<u8> = db
        .query_row("SELECT data FROM metadata WHERE id=1", [], |r| r.get(0))
        .map_err(err)?;
    let value: Metadata = decode(&bytes)?;
    if value.version != 1
        || value.namespace.len() != 64
        || !value.namespace.bytes().all(|b| b.is_ascii_hexdigit())
        || value.project.is_empty()
        || value.environment.is_empty()
        || value.next_activation == 0
    {
        return Err("invalid trigger catalog metadata".into());
    }
    Ok(value)
}
fn save_metadata(db: &Connection, value: &Metadata) -> Result<()> {
    db.execute("UPDATE metadata SET data=? WHERE id=1", [encode(value)?])
        .map_err(err)?;
    Ok(())
}
fn activation(db: &Connection, id: &str) -> Result<Activation> {
    let (stored_phase, stored_invocation, bytes): (String, Option<String>, Vec<u8>) = db
        .query_row(
            "SELECT phase,invocation,data FROM activations WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?;
    let value: Activation = decode(&bytes)?;
    value.validate()?;
    let invocation = match &value.starting().origin {
        StartingOrigin::Manual { invocation, .. } => Some(invocation.as_str()),
        StartingOrigin::Issue { .. } => None,
    };
    if value.id != id
        || stored_phase != phase(value.phase)
        || stored_invocation.as_deref() != invocation
    {
        return Err("catalog row does not match activation identity".into());
    }
    Ok(value)
}
fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(err)
}
fn check_root(root: &Path) -> Result<()> {
    let m = fs::symlink_metadata(root).map_err(err)?;
    if !m.is_dir() {
        return Err("catalog root must be a real directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if m.permissions().mode() & 0o077 != 0 {
            return Err("catalog root must be private (0700)".into());
        }
    }
    for name in ["catalog.sqlite3", "writer.lock"] {
        crate::run_store::regular(&root.join(name))?;
    }
    for name in [
        "catalog.sqlite3-wal",
        "catalog.sqlite3-shm",
        "catalog.sqlite3-journal",
    ] {
        let path = root.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            crate::run_store::regular(&path)?;
        }
    }
    Ok(())
}
impl Catalog {
    pub async fn initialize(
        root: &Path,
        project: &str,
        environment: &str,
        limits: CatalogLimits,
    ) -> Result<Self> {
        Self::open_worker(root, project, environment, limits, true).await
    }
    pub async fn open(
        root: &Path,
        project: &str,
        environment: &str,
        limits: CatalogLimits,
    ) -> Result<Self> {
        Self::open_worker(root, project, environment, limits, false).await
    }
    async fn open_worker(
        root: &Path,
        project: &str,
        environment: &str,
        limits: CatalogLimits,
        initialize: bool,
    ) -> Result<Self> {
        limits.validate()?;
        if project.trim().is_empty() || environment.trim().is_empty() {
            return Err("catalog project/environment must be explicit".into());
        }
        let root = root.to_owned();
        let project = project.to_owned();
        let environment = environment.to_owned();
        let path = root.clone();
        let p = project.clone();
        let e = environment.clone();
        let (jobs, mut queue) = mpsc::channel::<Job>(16);
        let (ready, receive) = oneshot::channel();
        let (closed, finished) = oneshot::channel();
        std::thread::Builder::new().name("adm-trigger-storage".into()).spawn(move || {
            let opened = (|| -> Result<(Connection, File)> {
                if initialize {
                    private_dir(&path)?;
                    drop(crate::run_store::new_private_file(&path.join("writer.lock"))?);
                    drop(crate::run_store::new_private_file(&path.join("catalog.sqlite3"))?);
                }
                check_root(&path)?;
                let lock = OpenOptions::new().read(true).write(true).open(path.join("writer.lock")).map_err(err)?;
                lock.try_lock().map_err(|_| "catalog already has a local writer")?;
                let mut db = crate::run_store::connection(&path.join("catalog.sqlite3"), true)?;
                if initialize {
                    db.pragma_update(None, "journal_mode", "WAL").map_err(err)?;
                    let tx = db.transaction().map_err(err)?;
                    tx.execute_batch("PRAGMA user_version=1; CREATE TABLE metadata(id INTEGER PRIMARY KEY CHECK(id=1),data BLOB NOT NULL); CREATE TABLE observations(workflow TEXT NOT NULL,trigger_id TEXT NOT NULL,data BLOB NOT NULL,PRIMARY KEY(workflow,trigger_id)); CREATE TABLE activations(id TEXT PRIMARY KEY,phase TEXT NOT NULL,invocation TEXT UNIQUE,data BLOB NOT NULL); CREATE TABLE discovery_status(workflow TEXT NOT NULL,trigger_id TEXT NOT NULL,reason BLOB NOT NULL,PRIMARY KEY(workflow,trigger_id));").map_err(err)?;
                    let namespace = crate::runner::issue_records::issue_digest(&(fs::canonicalize(&path).map_err(err)?, &p, &e))?;
                    tx.execute("INSERT INTO metadata VALUES(1,?)", [encode(&Metadata { version: 1, namespace, project: p.clone(), environment: e.clone(), epoch: 0, next_activation: 1, fingerprint: None, rules: vec![] })?]).map_err(err)?;
                    tx.commit().map_err(err)?;
                    File::open(&path).and_then(|f| f.sync_all()).map_err(err)?;
                }
                let meta = metadata(&db)?;
                if meta.project != p || meta.environment != e { return Err("catalog project/environment mismatch".into()); }
                // Opening never repairs a damaged activation or creates fresh history.
                let mut rows = db.prepare("SELECT id FROM activations").map_err(err)?;
                for id in rows.query_map([], |r| r.get::<_,String>(0)).map_err(err)? { activation(&db, &id.map_err(err)?)?; }
                drop(rows);
                Ok((db, lock))
            })();
            match opened {
                Ok((mut db, lock)) => {
                    if ready.send(Ok(())).is_ok() { while let Some(job) = queue.blocking_recv() { job(&mut db); } }
                    drop(db); drop(lock);
                }
                Err(error) => { let _ = ready.send(Err(error)); }
            }
            let _ = closed.send(());
        }).map_err(err)?;
        receive.await.map_err(err)??;
        Ok(Self {
            root,
            project,
            environment,
            limits,
            jobs,
            finished,
            faults: CatalogFailures::default(),
            stop: StopHandle::default(),
        })
    }
    async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, receive) = oneshot::channel();
        self.jobs
            .send(Box::new(move |db| {
                let _ = reply.send(work(db));
            }))
            .await
            .map_err(|_| "catalog worker closed")?;
        receive.await.map_err(err)?
    }
    pub fn directory(&self) -> &Path {
        &self.root
    }
    pub fn identities(&self) -> (&str, &str) {
        (&self.project, &self.environment)
    }
    pub fn failures(&self) -> CatalogFailures {
        self.faults.clone()
    }
    pub fn stop_handle(&self) -> StopHandle {
        self.stop.clone()
    }
    pub async fn close(self) -> Result<()> {
        drop(self.jobs);
        self.finished.await.map_err(err)
    }
    pub async fn start_epoch(&self, factory: Arc<ResolvedFactory>) -> Result<u64> {
        if factory.schema_version != 3 {
            return Err("trigger controller requires factory format 3".into());
        }
        let fingerprint = factory.fingerprint().map_err(err)?;
        if factory.canonical_bytes().map_err(err)?.len() > self.limits.snapshot_bytes {
            return Err("factory exceeds catalog snapshot bound".into());
        }
        if factory.workflows.is_empty() {
            return Err("trigger factory has no workflows".into());
        }
        for (name, connection) in &factory.issue_trackers {
            crate::issues::validate_connection_name(name)?;
            connection.validate()?;
        }
        let mut rules = Vec::new();
        for (workflow, sourced) in &factory.workflows {
            if workflow != &sourced.graph.id {
                return Err("workflow map identity mismatch".into());
            }
            let normalized = crate::validation::validate_workflow_in_factory(
                sourced.graph.clone(),
                &sourced.source,
                &factory.agents,
                3,
                &factory.issue_trackers,
                &crate::model::Limits::default(),
            )
            .map_err(err)?;
            if normalized != sourced.graph {
                return Err("workflow must be normalized before trigger activation".into());
            }
            for trigger in &sourced.graph.triggers {
                if let StartingTrigger::Issue {
                    id,
                    tracker,
                    reactivate_on_reentry,
                    ..
                } = trigger
                {
                    if rules.len() >= self.limits.rules {
                        return Err("catalog rule capacity exceeded".into());
                    }
                    let source = if sourced.graph.backlog.is_some() {
                        SettingSource::Workflow
                    } else if factory.trigger_defaults.backlog.is_some() {
                        SettingSource::Project
                    } else {
                        SettingSource::BuiltIn
                    };
                    rules.push(EffectiveRule {
                        workflow: workflow.clone(),
                        trigger: id.clone(),
                        tracker: tracker.clone(),
                        backlog: effective_backlog(&factory, workflow)?,
                        backlog_source: source,
                        reactivate_on_reentry: *reactivate_on_reentry,
                    });
                }
            }
            super::validate_triggers(
                &sourced.graph.triggers,
                3,
                sourced.graph.backlog,
                &factory.issue_trackers,
            )?;
        }
        let faults = self.faults.clone();
        self.call(move |db| {
            let tx = db.transaction().map_err(err)?;
            let mut meta = metadata(&tx)?;
            meta.epoch = meta.epoch.checked_add(1).ok_or("catalog epoch exhausted")?;
            meta.fingerprint = Some(fingerprint);
            meta.rules = rules;
            save_metadata(&tx, &meta)?;
            tx.execute("DELETE FROM observations", []).map_err(err)?;
            tx.execute("DELETE FROM discovery_status", [])
                .map_err(err)?;
            faults.commit(tx)?;
            Ok(meta.epoch)
        })
        .await
    }
    pub async fn epoch_identity(&self, epoch: u64) -> Result<String> {
        self.call(move |db| {
            let meta = metadata(db)?;
            if meta.epoch != epoch {
                return Err("stale discovery epoch".into());
            }
            Ok(format!("{}-{epoch}", meta.namespace))
        })
        .await
    }
    pub async fn observe(
        &self,
        epoch: u64,
        factory: Arc<ResolvedFactory>,
        workflow: String,
        trigger: String,
        matching: BTreeSet<IssueRef>,
    ) -> Result<Vec<Activation>> {
        let limits = self.limits.clone();
        let faults = self.faults.clone();
        let stop = self.stop.clone();
        self.call(move |db| {
            let tx = db.transaction().map_err(err)?; let mut meta = metadata(&tx)?;
            if meta.epoch != epoch || meta.fingerprint.as_deref() != Some(&factory.fingerprint().map_err(err)?) { return Err("stale observation epoch/factory".into()); }
            let graph = &factory.workflows.get(&workflow).ok_or("unknown workflow")?.graph;
            let StartingTrigger::Issue { tracker, reactivate_on_reentry, .. } = graph.triggers.iter().find(|t| t.id() == trigger).ok_or("unknown trigger")? else { return Err("observation is not an issue trigger".into()); };
            let connection = factory.issue_trackers.get(tracker).ok_or("unknown connection")?;
            for issue in &matching { issue.validate_connection(tracker)?; if issue.provider != connection.provider() || issue.scope != connection.scope()? { return Err("observation scope mismatch".into()); } }
            let bytes: Option<Vec<u8>> = tx.query_row("SELECT data FROM observations WHERE workflow=? AND trigger_id=?", params![workflow,trigger], |r| r.get(0)).optional().map_err(err)?;
            let state: ObservationState = bytes.as_deref().map(decode).transpose()?.unwrap_or_default();
            state.validate(limits.observations)?;
            for issue in &state.observed_matching { issue.validate_connection(tracker)?; if issue.provider != connection.provider() || issue.scope != connection.scope()? { return Err("stored observation scope mismatch".into()); } }
            let pending: usize = tx.query_row("SELECT count(*) FROM activations WHERE phase != 'finished'", [], |r| r.get(0)).map_err(err)?;
            let update = state.prepare(&matching, effective_backlog(&factory, &workflow)?, *reactivate_on_reentry, limits.observations, limits.pending.saturating_sub(pending))?;
            let mut accepted = Vec::new();
            for issue in update.activate {
                let value = new_activation(&mut meta, factory.clone(), &workflow, &trigger, StartingOrigin::Issue { issue })?;
                insert(&tx, &value, None)?; accepted.push(value);
            }
            tx.execute("INSERT INTO observations(workflow,trigger_id,data) VALUES(?,?,?) ON CONFLICT(workflow,trigger_id) DO UPDATE SET data=excluded.data", params![workflow,trigger,encode(&update.next)?]).map_err(err)?;
            tx.execute("DELETE FROM discovery_status WHERE workflow=? AND trigger_id=?", params![workflow,trigger]).map_err(err)?;
            save_metadata(&tx, &meta)?; faults.commit_acceptance(tx, &stop)?; Ok(accepted)
        }).await
    }
    pub async fn invoke(
        &self,
        epoch: u64,
        factory: Arc<ResolvedFactory>,
        workflow: String,
        trigger: String,
        invocation: String,
        issue: Option<IssueRef>,
    ) -> Result<Activation> {
        if invocation.is_empty() || invocation.len() > 256 {
            return Err("invalid manual invocation identity".into());
        }
        let limit = self.limits.pending;
        let faults = self.faults.clone();
        let stop = self.stop.clone();
        self.call(move |db| {
            let tx = db.transaction().map_err(err)?;
            let mut meta = metadata(&tx)?;
            let origin = StartingOrigin::Manual {
                invocation: invocation.clone(),
                issue,
            };
            if let Some(id) = tx
                .query_row(
                    "SELECT id FROM activations WHERE invocation=?",
                    [&invocation],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(err)?
            {
                let value = activation(&tx, &id)?;
                if value.header.workflow != workflow
                    || value.starting().trigger != trigger
                    || value.starting().origin != origin
                {
                    return Err("manual invocation identity reused for different input".into());
                }
                return Ok(value);
            }
            // Previously accepted invocations belong to their frozen definitions,
            // even when the current workflow or starting trigger no longer exists.
            super::manual_trigger(&factory, &workflow, &trigger)?;
            if meta.epoch != epoch
                || meta.fingerprint.as_deref() != Some(&factory.fingerprint().map_err(err)?)
            {
                return Err("stale manual invocation epoch/factory".into());
            }
            let count: usize = tx
                .query_row(
                    "SELECT count(*) FROM activations WHERE phase != 'finished'",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if count >= limit {
                return Err("trigger pending capacity saturated".into());
            }
            let value = new_activation(&mut meta, factory, &workflow, &trigger, origin)?;
            insert(&tx, &value, Some(&invocation))?;
            save_metadata(&tx, &meta)?;
            faults.commit_acceptance(tx, &stop)?;
            Ok(value)
        })
        .await
    }
    pub async fn discovery_status(
        &self,
        epoch: u64,
        workflow: String,
        trigger: String,
        reason: super::discovery::ScanError,
    ) -> Result<()> {
        let faults = self.faults.clone();
        self.call(move |db| {
            let tx = db.transaction().map_err(err)?;
            let meta = metadata(&tx)?;
            if meta.epoch != epoch || !meta.rules.iter().any(|r| r.workflow == workflow && r.trigger == trigger) { return Err("stale/unknown discovery status".into()); }
            tx.execute("INSERT INTO discovery_status VALUES(?,?,?) ON CONFLICT(workflow,trigger_id) DO UPDATE SET reason=excluded.reason", params![workflow, trigger, encode(&reason)?]).map_err(err)?;
            faults.commit(tx)
        }).await
    }
    pub async fn get(&self, id: String) -> Result<Activation> {
        self.call(move |db| activation(db, &id)).await
    }
    pub async fn pending(&self, limit: usize) -> Result<Vec<Activation>> {
        if limit == 0 || limit > 100 {
            return Err("activation page limit must be 1..100".into());
        }
        self.call(move |db| {
            let mut statement = db
                .prepare(
                    "SELECT id FROM activations WHERE phase != 'finished' ORDER BY rowid LIMIT ?",
                )
                .map_err(err)?;
            statement
                .query_map([limit], |r| r.get::<_, String>(0))
                .map_err(err)?
                .map(|id| activation(db, &id.map_err(err)?))
                .collect()
        })
        .await
    }
    pub(crate) async fn phase(
        &self,
        id: String,
        expected: ActivationPhase,
        next: ActivationPhase,
    ) -> Result<Activation> {
        let faults = self.faults.clone();
        self.call(move |db| {
            let tx = db.transaction().map_err(err)?;
            let mut value = activation(&tx, &id)?;
            if value.phase != expected {
                return Err("activation phase changed".into());
            }
            value.phase = next;
            tx.execute(
                "UPDATE activations SET phase=?,data=? WHERE id=?",
                params![phase(next), encode(&value)?, id],
            )
            .map_err(err)?;
            faults.commit(tx)?;
            Ok(value)
        })
        .await
    }
    pub async fn inspect(root: &Path, limit: usize) -> Result<CatalogView> {
        Self::inspect_with_runs(root, None, limit).await
    }
    /// Compose committed catalog and execution evidence, read-only and without
    /// acquiring either writer lease, repairing storage, or consulting trackers.
    pub async fn inspect_runs(root: &Path, runs: &Path, limit: usize) -> Result<CatalogView> {
        Self::inspect_with_runs(root, Some(runs), limit).await
    }
    async fn inspect_with_runs(
        root: &Path,
        runs: Option<&Path>,
        limit: usize,
    ) -> Result<CatalogView> {
        if limit == 0 || limit > 100 {
            return Err("inspection page limit must be 1..100".into());
        }
        let root = root.to_owned();
        let runs = runs.map(Path::to_owned);
        tokio::task::spawn_blocking(move || {
            check_root(&root)?;
            let mut db = crate::run_store::connection(&root.join("catalog.sqlite3"), false)?;
            let tx = db.transaction().map_err(err)?;
            let meta = metadata(&tx)?;
            let mut statement = tx
                .prepare("SELECT id FROM activations ORDER BY rowid DESC LIMIT ?")
                .map_err(err)?;
            let mut activations = Vec::new();
            for id in statement
                .query_map([limit], |r| r.get::<_, String>(0))
                .map_err(err)?
            {
                let value = activation(&tx, &id.map_err(err)?)?;
                activations.push(ActivationSummary {
                    id: value.id.clone(),
                    run: value.header.run.clone(),
                    workflow: value.header.workflow.clone(),
                    trigger: value.starting().trigger.clone(),
                    origin: value.starting().origin.clone(),
                    phase: value.phase,
                    recovery: match &runs {
                        Some(runs) => super::startup::inspect_recovery(runs, &value),
                        None => RecoveryStatus::NotInspected,
                    },
                });
            }
            drop(statement);
            let total: usize = tx
                .query_row("SELECT count(*) FROM activations", [], |r| r.get(0))
                .map_err(err)?;
            let has_more_activations = total > limit;
            let has_more_rules = meta.rules.len() > limit;
            let mut rules = Vec::new();
            for settings in meta.rules.into_iter().take(limit) {
                let bytes: Option<Vec<u8>> = tx
                    .query_row(
                        "SELECT data FROM observations WHERE workflow=? AND trigger_id=?",
                        params![settings.workflow, settings.trigger],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(err)?;
                let problem: Option<Vec<u8>> = tx
                    .query_row(
                        "SELECT reason FROM discovery_status WHERE workflow=? AND trigger_id=?",
                        params![settings.workflow, settings.trigger],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(err)?;
                let observations: Option<ObservationState> =
                    bytes.as_deref().map(decode).transpose()?;
                if let Some(state) = &observations {
                    state.validate(usize::MAX)?;
                    for issue in &state.observed_matching {
                        issue.validate_connection(&settings.tracker)?;
                    }
                }
                rules.push(RuleView {
                    settings,
                    observations,
                    problem: problem.as_deref().map(decode).transpose()?,
                });
            }
            tx.commit().map_err(err)?;
            Ok(CatalogView {
                project: meta.project,
                environment: meta.environment,
                epoch: meta.epoch,
                activations,
                rules,
                has_more_activations,
                has_more_rules,
            })
        })
        .await
        .map_err(err)?
    }
}
fn phase(value: ActivationPhase) -> &'static str {
    match value {
        ActivationPhase::Pending => "pending",
        ActivationPhase::Ready => "ready",
        ActivationPhase::Running => "running",
        ActivationPhase::Finished => "finished",
    }
}
fn insert(db: &Connection, value: &Activation, invocation: Option<&str>) -> Result<()> {
    value.validate()?;
    db.execute(
        "INSERT INTO activations(id,phase,invocation,data) VALUES(?,?,?,?)",
        params![value.id, phase(value.phase), invocation, encode(value)?],
    )
    .map_err(err)?;
    Ok(())
}
fn new_activation(
    meta: &mut Metadata,
    factory: Arc<ResolvedFactory>,
    workflow: &str,
    trigger: &str,
    origin: StartingOrigin,
) -> Result<Activation> {
    let id = format!("{}-{}", &meta.namespace[..32], meta.next_activation);
    meta.next_activation = meta
        .next_activation
        .checked_add(1)
        .ok_or("activation identity exhausted")?;
    let mut header = FrozenRun::new(
        (*factory).clone(),
        workflow,
        RunId::new(format!("trigger-{id}"))?,
        ProposalId::new(format!("context-{id}"))?,
        &meta.project,
        &meta.environment,
    )?;
    header.starting = Some(StartingContext {
        activation: id.clone(),
        trigger: trigger.into(),
        origin,
    });
    let value = Activation {
        id,
        epoch: meta.epoch,
        header,
        phase: ActivationPhase::Pending,
    };
    value.validate()?;
    Ok(value)
}
