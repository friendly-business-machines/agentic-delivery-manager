//! Transactional local state. A bounded blocking worker owns each connection and OS lock.
//! Construct explicitly; the factory validator never opens a database.
mod issue_journal;
mod issue_reconciliation;
mod issue_result_store;
use crate::runner::{issue_reconciliation::*, issue_records::*, issue_results::*, records::*};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

/// Version 2 supports signal termination. Frozen header/factory versions are
/// independent: header 1 has no issue tables; issue-capable header 2 requires them.
pub const CURRENT_STORE_VERSION: u32 = 2;

fn error(value: impl fmt::Display) -> String {
    value.to_string()
}
/// Strict decoding rejects duplicate object keys before typed deserialization.
pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    struct Unique(serde_json::Value);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Unique;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("plain JSON with unique object keys")
                }
                fn visit_map<A: MapAccess<'de>>(
                    self,
                    mut a: A,
                ) -> std::result::Result<Unique, A::Error> {
                    let mut map = serde_json::Map::new();
                    while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                        if map.insert(k, v).is_some() {
                            return Err(serde::de::Error::custom("duplicate JSON key"));
                        }
                    }
                    Ok(Unique(serde_json::Value::Object(map)))
                }
                fn visit_seq<A: SeqAccess<'de>>(
                    self,
                    mut a: A,
                ) -> std::result::Result<Unique, A::Error> {
                    let mut values = vec![];
                    while let Some(Unique(v)) = a.next_element()? {
                        values.push(v);
                    }
                    Ok(Unique(serde_json::Value::Array(values)))
                }
                fn visit_str<E: serde::de::Error>(self, s: &str) -> std::result::Result<Unique, E> {
                    Ok(Unique(s.into()))
                }
                fn visit_string<E: serde::de::Error>(
                    self,
                    s: String,
                ) -> std::result::Result<Unique, E> {
                    Ok(Unique(s.into()))
                }
                fn visit_u64<E: serde::de::Error>(self, n: u64) -> std::result::Result<Unique, E> {
                    Ok(Unique(n.into()))
                }
                fn visit_i64<E: serde::de::Error>(self, n: i64) -> std::result::Result<Unique, E> {
                    Ok(Unique(n.into()))
                }
                fn visit_f64<E: serde::de::Error>(self, n: f64) -> std::result::Result<Unique, E> {
                    serde_json::Number::from_f64(n)
                        .map(|n| Unique(serde_json::Value::Number(n)))
                        .ok_or_else(|| E::custom("nonfinite number"))
                }
                fn visit_bool<E: serde::de::Error>(
                    self,
                    n: bool,
                ) -> std::result::Result<Unique, E> {
                    Ok(Unique(n.into()))
                }
                fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Unique, E> {
                    Ok(Unique(serde_json::Value::Null))
                }
            }
            d.deserialize_any(V)
        }
    }
    let Unique(value) = serde_json::from_slice(bytes).map_err(error)?;
    serde_json::from_value(value).map_err(error)
}
pub(crate) fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(error)
}
fn number(value: u64) -> Result<i64> {
    value
        .try_into()
        .map_err(|_| "database integer exhausted".into())
}
fn raw_json(db: &Connection, table: &str) -> Result<Vec<u8>> {
    // Only callers' static schema names, never supplied identifiers.
    db.query_row(&format!("SELECT data FROM {table} WHERE id=1"), [], |r| {
        r.get(0)
    })
    .map_err(error)
}
fn private_directory(path: &Path, recursive: bool) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(error)
}
pub(crate) fn regular(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path).map_err(error)?.is_file() {
        return Err("run-store files must be regular files, not symlinks".into());
    }
    Ok(())
}
fn directory(root: &Path, run: &RunId) -> Result<PathBuf> {
    if root.to_str().is_none() {
        return Err("state-root paths must be valid UTF-8".into());
    }
    let name: String = Sha256::digest(run.as_str().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(root.join(name))
}
pub(crate) fn checked_directory(root: &Path, run: &RunId) -> Result<PathBuf> {
    let dir = directory(root, run)?;
    let metadata = fs::symlink_metadata(&dir).map_err(error)?;
    if !metadata.is_dir() {
        return Err("run directory must not be a symlink or special file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err("run directory is not private (requires mode 0700)".into());
        }
    }
    for name in ["run.sqlite3", "writer.lock"] {
        regular(&dir.join(name))?;
    }
    for name in ["run.sqlite3-wal", "run.sqlite3-shm", "run.sqlite3-journal"] {
        let path = dir.join(name);
        if path.try_exists().map_err(error)? || fs::symlink_metadata(&path).is_ok() {
            regular(&path)?;
        }
    }
    Ok(dir)
}
pub(crate) fn new_private_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(error)
}
pub(crate) fn connection(path: &Path, write: bool) -> Result<Connection> {
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags).map_err(error)?;
    db.busy_timeout(Duration::from_secs(5)).map_err(error)?;
    db.pragma_update(None, "foreign_keys", true)
        .map_err(error)?;
    if write {
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(error)?;
    }
    Ok(db)
}
pub(crate) fn load(db: &Connection, run: &RunId) -> Result<RunView> {
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(error)?;
    if !matches!(version, 1 | CURRENT_STORE_VERSION) {
        return Err("unsupported run-store version".into());
    }
    let header: FrozenRun = decode(&raw_json(db, "frozen")?)?;
    header.validate()?;
    if version == 1 && header.format_version != 1 {
        return Err("run-store schema/header version mismatch".into());
    }
    if &header.run != run {
        return Err("run identity mismatch".into());
    }
    let state: RunState = decode(&raw_json(db, "state")?)?;
    for visit in state.visits.values() {
        completion_version(version, &visit.completion)?;
    }
    state.validate(&header)?;
    let (revision, epoch, next): (u64, u64, u64) = db
        .query_row(
            "SELECT revision, epoch, next_sequence FROM state WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(error)?;
    if (revision, epoch, next) != (state.revision, state.epoch, state.next_sequence) {
        return Err("state metadata mismatch".into());
    }
    let mut query = db
        .prepare("SELECT id,ordinal,operation,data FROM visits ORDER BY ordinal")
        .map_err(error)?;
    let rows = query
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(error)?;
    for row in rows {
        let (id, ordinal, operation, data) = row.map_err(error)?;
        let visit: Visit = decode(&data)?;
        completion_version(version, &visit.completion)?;
        historical_visit(&header, &visit)?;
        if id != visit.id.as_str()
            || ordinal != visit.ordinal
            || operation.as_deref() != visit.operation.as_ref().map(OperationId::as_str)
        {
            return Err("visit ledger columns differ from captured evidence".into());
        }
        historical_references(db, &visit, state.next_sequence)?;
        if let Some(active) = state.visits.get(&visit.id) {
            if active != &visit {
                return Err("active visit differs from its durable ledger".into());
            }
        } else if !matches!(
            visit.status,
            VisitStatus::Completed | VisitStatus::Abandoned
        ) {
            return Err("unfinished history visit is missing from the frontier".into());
        }
    }
    validate_active_ledger(db, &header, &state)?;
    for (table, round_table) in [("rounds", true), ("questions", false)] {
        let foreign_key = if round_table { "fork_visit" } else { "visit" };
        let mut query = db
            .prepare(&format!("SELECT id,{foreign_key},data FROM {table}"))
            .map_err(error)?;
        let mut rows = query.query([]).map_err(error)?;
        while let Some(row) = rows.next().map_err(error)? {
            let id: String = row.get(0).map_err(error)?;
            let foreign: String = row.get(1).map_err(error)?;
            let data: Vec<u8> = row.get(2).map_err(error)?;
            if round_table {
                let round: Round = decode(&data)?;
                if round.id.as_str() != id || round.fork_visit.as_str() != foreign {
                    return Err("round ledger key mismatch".into());
                }
                internal_identity(round.id.as_str(), "round", state.next_sequence)?;
                internal_identity(round.fork_visit.as_str(), "visit", state.next_sequence)?;
                for token in std::iter::once(&round.parent).chain(round.children.values()) {
                    internal_identity(token.as_str(), "token", state.next_sequence)?;
                }
                validate_round(db, &header, &round, !state.rounds.contains_key(&round.id))?;
            } else {
                let question: Question = decode(&data)?;
                if question.id.as_str() != id || question.visit.as_str() != foreign {
                    return Err("question ledger key mismatch".into());
                }
                internal_identity(question.id.as_str(), "question", state.next_sequence)?;
                internal_identity(question.visit.as_str(), "visit", state.next_sequence)?;
                validate_question(db, &header, &question)?;
            }
        }
    }
    let issues = issue_journal::load(db, &header, &state)?;
    Ok(RunView {
        store_version: version,
        header,
        state,
        issues,
    })
}
fn completion_version(version: u32, completion: &Option<Completion>) -> Result<()> {
    if version == 1 && matches!(completion, Some(Completion::CommandSignaled { .. })) {
        return Err("signal termination is not supported in legacy run-store version 1".into());
    }
    Ok(())
}
fn internal_identity(text: &str, prefix: &str, next: u64) -> Result<()> {
    let number: u64 = text
        .strip_prefix(prefix)
        .and_then(|s| s.strip_prefix('-'))
        .ok_or("invalid historical identity")?
        .parse()
        .map_err(error)?;
    if number == 0 || number >= next || text != format!("{prefix}-{number}") {
        return Err(
            "history exceeds the identity high-water mark or uses a malformed identity".into(),
        );
    }
    Ok(())
}
fn historical_references(db: &Connection, visit: &Visit, next: u64) -> Result<()> {
    internal_identity(visit.id.as_str(), "visit", next)?;
    internal_identity(visit.token.as_str(), "token", next)?;
    if let Some(id) = &visit.operation {
        internal_identity(id.as_str(), "operation", next)?;
    }
    if let Some(id) = &visit.question {
        internal_identity(id.as_str(), "question", next)?;
    }
    if let Some(id) = &visit.session {
        internal_identity(id.as_str(), "session", next)?;
    }
    if visit.ancestry.len() != visit.lineage.len() {
        return Err("historical lineage/ancestry mismatch".into());
    }
    let mut expected_parent = None;
    let mut seen = std::collections::BTreeSet::new();
    for (id, branch) in visit.ancestry.iter().zip(&visit.lineage) {
        internal_identity(id.as_str(), "round", next)?;
        let round: Round = existing(db, "rounds", id.as_str())?
            .ok_or("historical visit references a missing round")?;
        if !seen.insert(id)
            || round.id != *id
            || round.fork != branch.fork
            || expected_parent
                .as_ref()
                .is_some_and(|parent| parent != &round.parent)
        {
            return Err("historical visit has inconsistent round ancestry".into());
        }
        expected_parent = Some(
            round
                .children
                .get(&branch.entry)
                .ok_or("historical branch is missing from its round")?
                .clone(),
        );
    }
    if expected_parent.is_some_and(|token| token != visit.token) {
        return Err("historical visit belongs to a different branch token".into());
    }
    Ok(())
}
fn historical_visit(header: &FrozenRun, visit: &Visit) -> Result<()> {
    let node = header
        .graph()
        .node(&visit.node)
        .ok_or("history references an unknown node")?;
    if visit.context.proposal != header.proposal
        || visit.id.as_str() != format!("visit-{}", visit.ordinal)
        || visit.ordinal == 0
    {
        return Err("invalid historical visit identity/context".into());
    }
    if node.context() == crate::model::Context::Task && visit.context.task.is_none() {
        return Err("historical task visit lacks context".into());
    }
    if node.executable() {
        if visit.operation.is_some()
            && !matches!(node, crate::model::Node::Issue { .. })
            && matches!(visit.status, VisitStatus::Running | VisitStatus::Completed)
            && !visit.started
        {
            return Err("operation evidence does not establish a start".into());
        }
        if (visit.status == VisitStatus::Completed) != visit.completion.is_some() {
            return Err("historical receipt/status mismatch".into());
        }
        match node {
            crate::model::Node::Agent { .. }
                if visit.operation.is_some()
                    && visit.session.is_some()
                    && visit.question.is_none() => {}
            crate::model::Node::Command { .. } | crate::model::Node::Issue { .. }
                if visit.operation.is_some()
                    && visit.question.is_none()
                    && visit.session.is_none() => {}
            crate::model::Node::Human { .. }
                if visit.operation.is_none()
                    && visit.question.is_some()
                    && visit.session.is_none() => {}
            _ => return Err("invalid historical operation identity".into()),
        }
        if let Some(c) = &visit.completion {
            c.outcome(node)?;
        }
    } else if visit.status != VisitStatus::Completed
        || visit.operation.is_some()
        || visit.question.is_some()
        || visit.session.is_some()
        || visit.completion.is_some()
        || visit.started
    {
        return Err("invalid structural visit".into());
    }
    Ok(())
}
fn write_visit(tx: &Transaction<'_>, header: &FrozenRun, visit: &Visit) -> Result<()> {
    historical_visit(header, visit)?;
    let mut query = tx
        .prepare("SELECT data FROM visits WHERE id=?")
        .map_err(error)?;
    let mut rows = query.query([visit.id.as_str()]).map_err(error)?;
    if let Some(row) = rows.next().map_err(error)? {
        let old: Visit = decode(&row.get::<_, Vec<u8>>(0).map_err(error)?)?;
        if old.context != visit.context
            || old.node != visit.node
            || old.ordinal != visit.ordinal
            || old.token != visit.token
            || old.operation != visit.operation
            || old.question != visit.question
            || old.session != visit.session
            || old.ancestry != visit.ancestry
            || old.lineage != visit.lineage
            || old.started && !visit.started
            || matches!(old.status, VisitStatus::Completed | VisitStatus::Abandoned)
                && old != *visit
        {
            return Err("attempt to overwrite immutable visit evidence".into());
        }
    }
    drop(rows);
    drop(query);
    tx.execute("INSERT INTO visits(id, ordinal, operation, data) VALUES (?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET data=excluded.data", params![visit.id.as_str(), number(visit.ordinal)?, visit.operation.as_ref().map(|v| v.as_str()), encode(visit)?]).map_err(error)?;
    Ok(())
}
fn write_state(tx: &Transaction<'_>, state: &RunState, kind: &str) -> Result<()> {
    tx.execute(
        "UPDATE state SET revision=?, epoch=?, next_sequence=?, data=? WHERE id=1",
        params![
            number(state.revision)?,
            number(state.epoch)?,
            number(state.next_sequence)?,
            encode(state)?
        ],
    )
    .map_err(error)?;
    tx.execute(
        "INSERT INTO events(revision, kind) VALUES (?, ?)",
        params![number(state.revision)?, kind],
    )
    .map_err(error)?;
    Ok(())
}

fn existing<T: DeserializeOwned>(db: &Connection, table: &str, id: &str) -> Result<Option<T>> {
    let bytes: Option<Vec<u8>> = db
        .query_row(&format!("SELECT data FROM {table} WHERE id=?"), [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(error)?;
    bytes.map(|bytes| decode(&bytes)).transpose()
}
fn validate_round(db: &Connection, header: &FrozenRun, round: &Round, closed: bool) -> Result<()> {
    let Some(crate::model::Node::Fork { branches, join, .. }) = header.graph().node(&round.fork)
    else {
        return Err("unknown historical fork".into());
    };
    if join != &round.join
        || branches
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            != round.children.keys().cloned().collect()
        || round
            .children
            .values()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != branches.len()
        || !round
            .arrived
            .is_subset(&round.children.values().cloned().collect())
    {
        return Err("invalid round ledger definition".into());
    }
    if closed && !round.abandoned && round.arrived.len() != round.children.len() {
        return Err("unfinished round missing from frontier".into());
    }
    let visit: Visit = existing(db, "visits", round.fork_visit.as_str())?
        .ok_or("round has no committed fork visit")?;
    if visit.node != round.fork
        || visit.token != round.parent
        || visit.status != VisitStatus::Completed
    {
        return Err("round/fork visit mismatch".into());
    }
    Ok(())
}
fn validate_question(db: &Connection, header: &FrozenRun, question: &Question) -> Result<()> {
    let visit: Visit = existing(db, "visits", question.visit.as_str())?
        .ok_or("question has no committed visit")?;
    let Some(crate::model::Node::Human {
        question: text,
        choices,
        ..
    }) = header.graph().node(&visit.node)
    else {
        return Err("historical question on nonhuman node".into());
    };
    if visit.question.as_ref() != Some(&question.id)
        || text != &question.question
        || choices != &question.choices
        || question.answer.as_ref()
            != visit.completion.as_ref().and_then(|c| {
                if let Completion::Human { choice } = c {
                    Some(choice)
                } else {
                    None
                }
            })
    {
        return Err("question ledger mismatch".into());
    }
    Ok(())
}
fn validate_active_ledger(db: &Connection, header: &FrozenRun, state: &RunState) -> Result<()> {
    for visit in state.visits.values() {
        if existing::<Visit>(db, "visits", visit.id.as_str())?.as_ref() != Some(visit) {
            return Err("missing or inconsistent visit ledger".into());
        }
    }
    for round in state.rounds.values() {
        if existing::<Round>(db, "rounds", round.id.as_str())?.as_ref() != Some(round) {
            return Err("missing or inconsistent round ledger".into());
        }
        validate_round(db, header, round, false)?;
    }
    for question in state.questions.values() {
        if existing::<Question>(db, "questions", question.id.as_str())?.as_ref() != Some(question) {
            return Err("missing or inconsistent question ledger".into());
        }
        validate_question(db, header, question)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct RunView {
    pub store_version: u32,
    pub header: FrozenRun,
    pub state: RunState,
    pub issues: IssueLedger,
}
impl RunView {
    /// A checkpoint is not an exact observation of an unclean controller's final interval.
    pub fn checkpoint_uncertainty(&self) -> bool {
        self.state.runtime.unmeasured_tail || !self.state.clean_checkpoint
    }
}
#[derive(Clone)]
pub struct CloseObserver(pub(crate) watch::Receiver<bool>);
impl CloseObserver {
    /// Wait for worker teardown and lock release, NOT proof of backend quiescence.
    pub async fn wait(mut self) -> Result<()> {
        loop {
            let closed = *self.0.borrow();
            if closed {
                return Ok(());
            }
            self.0.changed().await.map_err(error)?;
        }
    }
}
#[derive(Debug, Clone)]
pub struct HistoryPage {
    pub revision: u64,
    pub visits: Vec<Visit>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitFault {
    Before = 1,
    During = 2,
    AfterCommit = 3,
}
#[derive(Debug, Clone, Default)]
pub struct FailureInjector(Arc<Mutex<Option<FaultPlan>>>);
#[derive(Debug)]
struct FaultPlan {
    kind: Option<String>,
    fault: CommitFault,
}
impl FailureInjector {
    /// Explicit failure injection for fake-driven recovery tests, not a delivery control.
    pub fn next_commit(&self, fault: CommitFault) {
        *self.0.lock().unwrap() = Some(FaultPlan { kind: None, fault });
    }
    pub fn next_transition(&self, kind: &str, fault: CommitFault) {
        *self.0.lock().unwrap() = Some(FaultPlan {
            kind: Some(kind.into()),
            fault,
        });
    }
    pub(crate) fn take(&self, kind: &str) -> u8 {
        let mut plan = self.0.lock().unwrap();
        if plan
            .as_ref()
            .is_some_and(|p| p.kind.as_deref().is_none_or(|target| target == kind))
        {
            plan.take().unwrap().fault as u8
        } else {
            0
        }
    }
}
#[derive(Debug, Clone, Default)]
pub struct Archive {
    pub visits: Vec<Visit>,
    pub rounds: Vec<Round>,
    pub questions: Vec<Question>,
    pub issue_operations: Vec<IssueOperationRecord>,
    pub issue_bindings: Vec<IssueBindingRecord>,
    pub issue_results: Vec<IssueResultRecord>,
    pub issue_reconciliation: Vec<IssueReconciliationRecord>,
}
struct Save {
    state: RunState,
    archive: Archive,
    kind: String,
    response: oneshot::Sender<Result<RunView>>,
}
pub struct RunStore {
    directory: PathBuf,
    view: RunView,
    sender: mpsc::Sender<Save>,
    faults: FailureInjector,
    finished: oneshot::Receiver<()>,
    closed: watch::Receiver<bool>,
}
impl RunStore {
    pub fn view(&self) -> &RunView {
        &self.view
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn failure_injector(&self) -> FailureInjector {
        self.faults.clone()
    }
    pub fn closed(&self) -> CloseObserver {
        CloseObserver(self.closed.clone())
    }
    pub async fn create(root: &Path, header: FrozenRun) -> Result<Self> {
        let root = root.to_owned();
        let dir = directory(&root, &header.run)?;
        Self::worker(dir.clone(), move || {
            header.validate()?;
            if !root.try_exists().map_err(error)? { private_directory(&root, true)?; }
            private_directory(&dir, false)?;
            let lock = new_private_file(&dir.join("writer.lock"))?;
            lock.try_lock().map_err(error)?;
            drop(new_private_file(&dir.join("run.sqlite3"))?);
            let mut db = connection(&dir.join("run.sqlite3"), true)?;
            db.pragma_update(None, "journal_mode", "WAL").map_err(error)?;
            db.execute_batch("PRAGMA user_version=2;
                CREATE TABLE frozen(id INTEGER PRIMARY KEY CHECK(id=1), data BLOB NOT NULL);
                CREATE TABLE state(id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL, epoch INTEGER NOT NULL, next_sequence INTEGER NOT NULL, data BLOB NOT NULL);
                CREATE TABLE visits(id TEXT PRIMARY KEY, ordinal INTEGER UNIQUE NOT NULL, operation TEXT UNIQUE, data BLOB NOT NULL);
                CREATE TABLE rounds(id TEXT PRIMARY KEY, fork_visit TEXT NOT NULL REFERENCES visits(id), data BLOB NOT NULL);
                CREATE TABLE questions(id TEXT PRIMARY KEY, visit TEXT NOT NULL REFERENCES visits(id), data BLOB NOT NULL);
                CREATE TABLE events(revision INTEGER PRIMARY KEY, kind TEXT NOT NULL);").map_err(error)?;
            if matches!(header.format_version, 2 | 3) {
                db.execute_batch("CREATE TABLE issue_operations(operation TEXT PRIMARY KEY, visit TEXT UNIQUE NOT NULL REFERENCES visits(id), data BLOB NOT NULL);
                    CREATE TABLE issue_bindings(token TEXT PRIMARY KEY, data BLOB NOT NULL);
                    CREATE TABLE issue_results(operation TEXT PRIMARY KEY, visit TEXT UNIQUE NOT NULL REFERENCES visits(id), data BLOB NOT NULL);
                    CREATE TABLE issue_reconciliation(revision INTEGER PRIMARY KEY, operation TEXT NOT NULL REFERENCES issue_operations(operation), data BLOB NOT NULL);").map_err(error)?;
                db.pragma_update(None, "user_version", 2).map_err(error)?;
            }
            let mut state = RunState::initial(&header)?; state.epoch = 1;
            let tx = db.transaction().map_err(error)?;
            tx.execute("INSERT INTO frozen VALUES (1, ?)", [encode(&header)?]).map_err(error)?;
            tx.execute("INSERT INTO state VALUES (1, 0, 1, ?, ?)", params![number(state.next_sequence)?, encode(&state)?]).map_err(error)?;
            tx.execute("INSERT INTO events VALUES (0, 'created')", []).map_err(error)?;
            tx.commit().map_err(error)?;
            Ok((db, lock, RunView { store_version: CURRENT_STORE_VERSION, header, state, issues: IssueLedger::default() }))
        }).await
    }
    pub async fn open(root: &Path, run: &RunId, project: &str, environment: &str) -> Result<Self> {
        let dir = checked_directory(root, run)?;
        let run = run.clone();
        let project = project.to_owned();
        let environment = environment.to_owned();
        Self::worker(dir.clone(), move || {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join("writer.lock"))
                .map_err(error)?;
            lock.try_lock()
                .map_err(|e| format!("run already has a local writer: {e}"))?;
            let mut reader = connection(&dir.join("run.sqlite3"), false)?;
            let tx = reader.transaction().map_err(error)?;
            let mut view = load(&tx, &run)?;
            if view.store_version != CURRENT_STORE_VERSION {
                return Err(
                    "legacy run-store version requires explicit migration before writing".into(),
                );
            }
            tx.commit().map_err(error)?;
            drop(reader);
            if view.header.project != project || view.header.environment != environment {
                return Err(
                    "project/environment mismatch; cross-environment resume is unsupported".into(),
                );
            }
            view.state.epoch = view
                .state
                .epoch
                .checked_add(1)
                .ok_or("writer epoch exhausted")?;
            view.state.revision = view
                .state
                .revision
                .checked_add(1)
                .ok_or("revision exhausted")?;
            view.state.runtime.unmeasured_tail |= !view.state.clean_checkpoint;
            let mut db = connection(&dir.join("run.sqlite3"), true)?;
            let tx = db.transaction().map_err(error)?;
            write_state(&tx, &view.state, "writer_acquired")?;
            tx.commit().map_err(error)?;
            Ok((db, lock, view))
        })
        .await
    }
    /// Explicit metadata-only v1 -> v2 migration. Does not advance the run, acquire
    /// a new execution epoch, construct adapters or create a native evidence journal.
    ///
    /// ```no_run
    /// use agentic_delivery_manager::{run_store::RunStore, runner::records::RunId};
    /// # async fn example(root: &std::path::Path, run: &RunId) -> Result<(), String> {
    /// let view = RunStore::inspect(root, run).await?;
    /// if view.store_version == 1 {
    ///     RunStore::migrate(root, run, "project", "environment").await?;
    /// }
    /// let writer = RunStore::open(root, run, "project", "environment").await?;
    /// writer.close().await?; // lock release is not backend quiescence
    /// # Ok(()) }
    /// ```
    pub async fn migrate(
        root: &Path,
        run: &RunId,
        project: &str,
        environment: &str,
    ) -> Result<RunView> {
        Self::migrate_with_faults(root, run, project, environment, FailureInjector::default()).await
    }
    /// Failure-injection seam for migration acceptance tests. A lost acknowledgement
    /// after commit is an error; inspect the durable store before deciding to retry.
    pub async fn migrate_with_faults(
        root: &Path,
        run: &RunId,
        project: &str,
        environment: &str,
        faults: FailureInjector,
    ) -> Result<RunView> {
        let dir = checked_directory(root, run)?;
        let run = run.clone();
        let project = project.to_owned();
        let environment = environment.to_owned();
        tokio::task::spawn_blocking(move || {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join("writer.lock"))
                .map_err(error)?;
            lock.try_lock()
                .map_err(|e| format!("run already has a local writer: {e}"))?;
            let mut reader = connection(&dir.join("run.sqlite3"), false)?;
            let tx = reader.transaction().map_err(error)?;
            let view = load(&tx, &run)?;
            if view.header.project != project || view.header.environment != environment {
                return Err("project/environment mismatch; migration refused".into());
            }
            tx.commit().map_err(error)?;
            drop(reader);
            if view.store_version == CURRENT_STORE_VERSION {
                return Ok(view);
            }
            let fault = faults.take("migration");
            if fault == CommitFault::Before as u8 {
                return Err("injected failure before migration".into());
            }
            let mut db = connection(&dir.join("run.sqlite3"), true)?;
            let tx = db.transaction().map_err(error)?;
            let mut migrated = load(&tx, &run)?;
            if migrated.store_version != 1 {
                return Err("migration source version changed".into());
            }
            tx.pragma_update(None, "user_version", CURRENT_STORE_VERSION)
                .map_err(error)?;
            if fault == CommitFault::During as u8 {
                return Err("injected failure during migration; rolled back".into());
            }
            tx.commit().map_err(error)?;
            migrated.store_version = CURRENT_STORE_VERSION;
            if fault == CommitFault::AfterCommit as u8 {
                return Err(
                    "injected lost migration acknowledgement; inspect durable state".into(),
                );
            }
            Ok(migrated)
        })
        .await
        .map_err(error)?
    }
    async fn worker(
        dir: PathBuf,
        initialize: impl FnOnce() -> Result<(Connection, File, RunView)> + Send + 'static,
    ) -> Result<Self> {
        let (sender, mut receiver) = mpsc::channel::<Save>(1);
        let (ready, response) = oneshot::channel();
        let (completed, finished) = oneshot::channel();
        let (closed_sender, closed) = watch::channel(false);
        let faults = FailureInjector::default();
        let worker_faults = faults.clone();
        // A lifetime-long receiver must not occupy Tokio's finite blocking pool:
        // inspections and other blocking work still need that pool while writers live.
        std::thread::Builder::new()
            .name("adm-run-store".into())
            .spawn(move || {
                let (mut db, _lock, mut view) = match initialize() {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                if ready.send(Ok(view.clone())).is_err() {
                    return;
                }
                while let Some(save) = receiver.blocking_recv() {
                    let result = save_transaction(
                        &mut db,
                        &view,
                        save.state,
                        save.archive,
                        &save.kind,
                        worker_faults.take(&save.kind),
                    );
                    match result {
                        Ok((saved, ambiguous)) => {
                            view = saved.clone();
                            let _ = save.response.send(if ambiguous {
                                Err(
                                    "injected lost commit acknowledgement; inspect durable state"
                                        .into(),
                                )
                            } else {
                                Ok(saved)
                            });
                        }
                        Err(e) => {
                            let _ = save.response.send(Err(e));
                        }
                    }
                }
                drop(db);
                drop(_lock);
                closed_sender.send_replace(true);
                let _ = completed.send(());
            })
            .map_err(error)?;
        let view = response.await.map_err(error)??;
        Ok(Self {
            directory: dir,
            view,
            sender,
            faults,
            finished,
            closed,
        })
    }
    /// Commit a resolved issue intent under this store's existing writer/revision.
    /// No provider call is released by preparation.
    pub async fn prepare_issue(
        &mut self,
        state: RunState,
        prepared: PreparedIssueRequest,
    ) -> Result<RunState> {
        if self.view.issues.results.contains_key(&prepared.operation)
            || self
                .view
                .issues
                .operations
                .contains_key(&prepared.operation)
        {
            return Err("issue operation already has a durable request".into());
        }
        let bindings = prepared.binding_snapshot.clone().into_iter().collect();
        self.commit(
            state,
            Archive {
                issue_operations: vec![IssueOperationRecord {
                    prepared,
                    stage: IssueSendStage::Prepared,
                }],
                issue_bindings: bindings,
                ..Archive::default()
            },
            "issue_prepared",
        )
        .await
    }
    /// Release one local send only after its durable may-have-started boundary.
    /// Lost commit acknowledgement returns no permit; inspect/reconcile instead.
    pub async fn release_issue(&mut self, operation: &OperationId) -> Result<IssueReleasePermit> {
        if !matches!(self.view.state.phase, Phase::Running | Phase::Waiting)
            || self.view.state.administrative_hold
            || !self.view.state.uncertain.is_empty()
            || self.view.state.runtime.exhausted && !self.view.state.runtime.handler_started
        {
            return Err("issue dispatch is stopped, paused, or requires reconciliation".into());
        }
        let mut record = self
            .view
            .issues
            .operations
            .get(operation)
            .ok_or("issue request has not been prepared")?
            .clone();
        if record.stage != IssueSendStage::Prepared
            || self.view.issues.results.contains_key(operation)
        {
            return Err("issue send was already released; reconcile instead of retrying".into());
        }
        record.stage = IssueSendStage::MayHaveStarted;
        let prepared = record.prepared.clone();
        self.commit(
            self.view.state.clone(),
            Archive {
                issue_operations: vec![record],
                ..Archive::default()
            },
            "issue_send_released",
        )
        .await?;
        Ok(IssueReleasePermit::new(prepared))
    }
    /// Wait for the blocking worker to close SQLite and release local ownership.
    pub async fn close(self) -> Result<()> {
        let Self {
            sender, finished, ..
        } = self;
        drop(sender);
        finished.await.map_err(error)
    }
    pub async fn commit(
        &mut self,
        state: RunState,
        archive: Archive,
        kind: impl Into<String>,
    ) -> Result<RunState> {
        let (response, receive) = oneshot::channel();
        self.sender
            .send(Save {
                state,
                archive,
                kind: kind.into(),
                response,
            })
            .await
            .map_err(error)?;
        let view = receive.await.map_err(error)??;
        self.view = view;
        Ok(self.view.state.clone())
    }
    pub async fn inspect(root: &Path, run: &RunId) -> Result<RunView> {
        let dir = checked_directory(root, run)?;
        let run = run.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = connection(&dir.join("run.sqlite3"), false)?;
            let tx = db.transaction().map_err(error)?;
            let view = load(&tx, &run)?;
            tx.commit().map_err(error)?;
            Ok(view)
        })
        .await
        .map_err(error)?
    }
    pub async fn history(
        root: &Path,
        run: &RunId,
        revision: u64,
        after_ordinal: u64,
        limit: usize,
    ) -> Result<HistoryPage> {
        if limit == 0 || limit > 1000 {
            return Err("history page size must be 1..1000".into());
        }
        let dir = checked_directory(root, run)?;
        let run = run.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = connection(&dir.join("run.sqlite3"), false)?;
            let tx = db.transaction().map_err(error)?;
            let view = load(&tx, &run)?;
            if view.state.revision != revision {
                return Err("history revision changed; inspect again".into());
            }
            let mut query = tx
                .prepare("SELECT data FROM visits WHERE ordinal > ? ORDER BY ordinal LIMIT ?")
                .map_err(error)?;
            let mut rows = query
                .query(params![number(after_ordinal)?, limit as u64])
                .map_err(error)?;
            let mut visits = vec![];
            while let Some(row) = rows.next().map_err(error)? {
                visits.push(decode(&row.get::<_, Vec<u8>>(0).map_err(error)?)?);
            }
            Ok(HistoryPage { revision, visits })
        })
        .await
        .map_err(error)?
    }
}
fn save_transaction(
    db: &mut Connection,
    current: &RunView,
    mut state: RunState,
    archive: Archive,
    kind: &str,
    fault: u8,
) -> Result<(RunView, bool)> {
    if current.store_version != CURRENT_STORE_VERSION {
        return Err("legacy run-store version requires explicit migration before writing".into());
    }
    if fault == CommitFault::Before as u8 {
        return Err("injected failure before transaction".into());
    }
    if state.revision != current.state.revision
        || state.epoch != current.state.epoch
        || state.next_sequence < current.state.next_sequence
        || state.runtime.consumed < current.state.runtime.consumed
        || current.state.runtime.exhausted && !state.runtime.exhausted
        || current.state.runtime.handler_started && !state.runtime.handler_started
    {
        return Err("stale writer/revision or regressing run state".into());
    }
    if matches!(current.state.phase, Phase::Completed { .. }) {
        return Err("completed runs are immutable".into());
    }
    let key = |c: &crate::decisions::CounterRecord| {
        (
            c.run.clone(),
            c.workflow.clone(),
            c.source.clone(),
            c.outcome.clone(),
            c.scope,
            c.identity.clone(),
        )
    };
    let counters: BTreeMap<_, _> = state.counters.iter().map(|c| (key(c), c.count)).collect();
    if current.state.counters.iter().any(|old| {
        counters
            .get(&key(old))
            .is_none_or(|count| *count < old.count)
    }) {
        return Err("counter allowance cannot be reset or removed".into());
    }
    state.revision = state.revision.checked_add(1).ok_or("revision exhausted")?;
    state.validate(&current.header)?;
    let tx = db.transaction().map_err(error)?;
    let persisted: (u64, u64) = tx
        .query_row("SELECT revision,epoch FROM state WHERE id=1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(error)?;
    if persisted != (current.state.revision, current.state.epoch) {
        return Err("stale database revision or writer epoch".into());
    }
    let mut changed: BTreeMap<_, _> = state
        .visits
        .iter()
        .map(|(id, v)| (id.clone(), v.clone()))
        .collect();
    for old in current.state.rounds.values() {
        if !state.rounds.contains_key(&old.id) && !archive.rounds.iter().any(|r| r.id == old.id) {
            return Err("removed round lacks its final archive record".into());
        }
    }
    for old in current.state.questions.values() {
        if !state.questions.contains_key(&old.id)
            && !archive.questions.iter().any(|q| q.id == old.id)
        {
            return Err("removed question lacks its final archive record".into());
        }
    }
    for visit in archive.visits {
        if let Some(other) = changed.insert(visit.id.clone(), visit.clone())
            && other != visit
        {
            return Err("conflicting visit updates".into());
        }
    }
    for old in current.state.visits.values() {
        if !changed.contains_key(&old.id) {
            return Err("removed visit lacks its final archive record".into());
        }
    }
    if let Phase::Completed { result } = &state.phase
        && !changed.values().any(|v| v.status == VisitStatus::Completed && v.ancestry.is_empty() && matches!(current.header.graph().node(&v.node), Some(crate::model::Node::Terminal { result: actual, .. }) if actual == result))
    { return Err("completion has no committed terminal visit".into()); }
    for visit in changed.values() {
        if visit.ordinal >= state.next_sequence {
            return Err("visit exceeds identity allocator".into());
        }
        write_visit(&tx, &current.header, visit)?;
    }
    for round in state.rounds.values().chain(archive.rounds.iter()) {
        validate_round(
            &tx,
            &current.header,
            round,
            !state.rounds.contains_key(&round.id),
        )?;
        if let Some(old) = existing::<Round>(&tx, "rounds", round.id.as_str())?
            && (old.fork_visit != round.fork_visit
                || old.fork != round.fork
                || old.join != round.join
                || old.parent != round.parent
                || old.children != round.children
                || !old.arrived.is_subset(&round.arrived)
                || old.abandoned && !round.abandoned)
        {
            return Err("attempt to overwrite immutable round evidence".into());
        }
        tx.execute(
            "INSERT INTO rounds(id,fork_visit,data) VALUES (?, ?, ?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            params![round.id.as_str(), round.fork_visit.as_str(), encode(round)?],
        )
        .map_err(error)?;
    }
    for question in state.questions.values().chain(archive.questions.iter()) {
        validate_question(&tx, &current.header, question)?;
        if let Some(old) = existing::<Question>(&tx, "questions", question.id.as_str())?
            && (old.visit != question.visit
                || old.question != question.question
                || old.choices != question.choices
                || old.answer.is_some() && old.answer != question.answer)
        {
            return Err("attempt to overwrite immutable question evidence".into());
        }
        tx.execute(
            "INSERT INTO questions(id,visit,data) VALUES (?, ?, ?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            params![question.id.as_str(), question.visit.as_str(), encode(question)?],
        )
        .map_err(error)?;
    }
    for visit in changed.values() {
        historical_references(&tx, visit, state.next_sequence)?;
    }
    validate_active_ledger(&tx, &current.header, &state)?;
    let issues = issue_journal::write(
        &tx,
        current,
        &state,
        &changed,
        issue_journal::Changes {
            operations: archive.issue_operations,
            bindings: archive.issue_bindings,
            results: archive.issue_results,
            reconciliation: archive.issue_reconciliation,
        },
    )?;
    write_state(&tx, &state, kind)?;
    if fault == CommitFault::During as u8 {
        return Err("injected failure during transaction; rolled back".into());
    }
    tx.commit().map_err(error)?;
    Ok((
        RunView {
            store_version: current.store_version,
            header: current.header.clone(),
            state,
            issues,
        },
        fault == CommitFault::AfterCommit as u8,
    ))
}
