//! Bounded, incremental Boolean scans. Partial scans never establish nonmatches.
use super::Criteria;
use crate::issues::{
    integrations::{DiscoveryRead, TrackerIntegrations, UNSETTLED_DISCOVERY},
    *,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanError {
    Unsupported,
    Incomplete,
    Invalid,
    Limit,
    Deadline,
    Read,
    Uncertain,
}
pub type ReadFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ScanError>> + Send + 'a>>;
pub trait DetectionPort: Send + Sync {
    fn read<'a>(
        &'a self,
        request: &'a DiscoveryRead,
        connection: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>>;
    fn cancel<'a>(&'a self, _request: &'a DiscoveryRead) -> ReadFuture<'a, ()> {
        Box::pin(async { Err(ScanError::Uncertain) })
    }
    /// Confirm local discovery scopes are settled; absence of an observer is not proof.
    fn settle(&self) -> ReadFuture<'_, ()>;
}
/// Explicit real-provider composition. No environment lookup unless selected by the host.
pub struct IntegratedReader {
    integrations: Arc<TrackerIntegrations>,
    credentials: Arc<dyn CredentialPort>,
    preparation: Arc<tokio::sync::Semaphore>,
    unsettled: Mutex<BTreeMap<String, DiscoveryRead>>,
    evidence_lost: AtomicBool,
}
impl IntegratedReader {
    pub fn new(
        integrations: Arc<TrackerIntegrations>,
        credentials: Arc<dyn CredentialPort>,
        credential_workers: usize,
    ) -> Result<Self, ScanError> {
        if credential_workers == 0 || credential_workers > tokio::sync::Semaphore::MAX_PERMITS {
            return Err(ScanError::Limit);
        }
        Ok(Self {
            integrations,
            credentials,
            preparation: Arc::new(tokio::sync::Semaphore::new(credential_workers)),
            unsettled: Mutex::new(BTreeMap::new()),
            evidence_lost: AtomicBool::new(false),
        })
    }
    fn retain_unsettled(&self, request: &DiscoveryRead) -> Result<(), ScanError> {
        let key = crate::runner::issue_records::issue_digest(&(
            &request.epoch,
            &request.read,
            &request.connection,
        ))
        .map_err(|_| ScanError::Invalid)?;
        let mut unsettled = self.unsettled.lock().map_err(|_| ScanError::Uncertain)?;
        if unsettled.len() >= 128 && !unsettled.contains_key(&key) {
            self.evidence_lost.store(true, Ordering::SeqCst);
        } else {
            unsettled.insert(key, request.clone());
        }
        Ok(())
    }
}
impl DetectionPort for IntegratedReader {
    fn read<'a>(
        &'a self,
        request: &'a DiscoveryRead,
        connection: &'a TrackerConnection,
    ) -> ReadFuture<'a, Page<IssueRef>> {
        Box::pin(async move {
            if self.evidence_lost.load(Ordering::SeqCst) {
                return Err(ScanError::Uncertain);
            }
            let permit = self
                .preparation
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ScanError::Read)?;
            let credentials = self.credentials.clone();
            let config = connection.clone();
            let secret = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                resolve_credentials(&config, credentials.as_ref())
            })
            .await
            .map_err(|_| ScanError::Read)?
            .map_err(|_| ScanError::Read)?;
            let result = match self
                .integrations
                .read(request, connection, secret.as_ref())
                .await
            {
                Ok(result) => result.into_result(),
                Err(reason) if reason == UNSETTLED_DISCOVERY => {
                    self.retain_unsettled(request)?;
                    return Err(ScanError::Uncertain);
                }
                Err(_) => return Err(ScanError::Read),
            };
            match (result.outcome, result.data) {
                (Outcome::Succeeded | Outcome::Empty, ResultData::Issues(page)) => Ok(Page {
                    items: page.items.into_iter().map(|item| item.reference).collect(),
                    continuation: page.continuation,
                    completeness: page.completeness,
                }),
                (Outcome::Unsupported, _) => Err(ScanError::Unsupported),
                _ => Err(ScanError::Read),
            }
        })
    }
    fn cancel<'a>(&'a self, request: &'a DiscoveryRead) -> ReadFuture<'a, ()> {
        Box::pin(async move {
            self.retain_unsettled(request)?;
            self.settle().await
        })
    }
    fn settle(&self) -> ReadFuture<'_, ()> {
        Box::pin(async move {
            if self.evidence_lost.load(Ordering::SeqCst) {
                return Err(ScanError::Uncertain);
            }
            let pending: Vec<_> = self
                .unsettled
                .lock()
                .map_err(|_| ScanError::Uncertain)?
                .iter()
                .map(|(key, read)| (key.clone(), read.clone()))
                .collect();
            let mut uncertain = false;
            for (key, read) in pending {
                if self.integrations.cancel_read(&read).await.is_ok() {
                    self.unsettled
                        .lock()
                        .map_err(|_| ScanError::Uncertain)?
                        .remove(&key);
                } else {
                    uncertain = true;
                }
            }
            if uncertain {
                Err(ScanError::Uncertain)
            } else {
                Ok(())
            }
        })
    }
}
#[derive(Debug, Clone)]
pub struct ScanLimits {
    pub pages_per_turn: usize,
    pub max_pages: usize,
    pub max_items: usize,
    pub deadline: Duration,
}
impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            pages_per_turn: 4,
            max_pages: 128,
            max_items: 10_000,
            deadline: Duration::from_secs(30),
        }
    }
}
impl ScanLimits {
    pub fn validate(&self) -> Result<(), ScanError> {
        if self.pages_per_turn == 0
            || self.max_pages == 0
            || self.max_items == 0
            || self.deadline.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.deadline)
                .is_none()
        {
            Err(ScanError::Limit)
        } else {
            Ok(())
        }
    }
}
/// Stable identity excludes incidental metadata that can appear in later reads.
pub fn issue_identity(issue: &IssueRef) -> IssueRef {
    let mut issue = issue.clone();
    match &mut issue.native {
        NativeIssueId::Number { api_id, .. } => *api_id = None,
        NativeIssueId::Linear { identifier, .. } => *identifier = None,
        NativeIssueId::Local { .. } => (),
    }
    issue
}
#[derive(Debug)]
enum Plan {
    Leaf(usize),
    And(Vec<Plan>),
    Or(Vec<Plan>),
}
impl Plan {
    fn build(criteria: &Criteria, queries: &mut Vec<IssueQuery>) -> Result<Self, ScanError> {
        Ok(match criteria {
            Criteria::And { conditions } => Self::And(
                conditions
                    .iter()
                    .map(|c| Self::build(c, queries))
                    .collect::<Result<_, _>>()?,
            ),
            Criteria::Or { conditions } => Self::Or(
                conditions
                    .iter()
                    .map(|c| Self::build(c, queries))
                    .collect::<Result<_, _>>()?,
            ),
            leaf => {
                let query = leaf.query().map_err(|_| ScanError::Invalid)?;
                let i = queries.len();
                queries.push(query);
                Self::Leaf(i)
            }
        })
    }
    fn evaluate(&self, sets: &[BTreeSet<IssueRef>]) -> BTreeSet<IssueRef> {
        match self {
            Self::Leaf(i) => sets[*i].clone(),
            Self::And(children) => {
                let mut result = children[0].evaluate(sets);
                for child in &children[1..] {
                    result = result
                        .intersection(&child.evaluate(sets))
                        .cloned()
                        .collect();
                }
                result
            }
            Self::Or(children) => children
                .iter()
                .flat_map(|child| child.evaluate(sets))
                .collect(),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum ScanProgress {
    Pending,
    Complete(BTreeSet<IssueRef>),
}
/// One scan is advanced in bounded turns, allowing the controller to service other triggers.
pub struct Scan {
    epoch: String,
    prefix: String,
    connection: String,
    plan: Plan,
    queries: Vec<IssueQuery>,
    sets: Vec<BTreeSet<IssueRef>>,
    leaf: usize,
    pages: usize,
    items: usize,
    cursors: BTreeSet<String>,
    cursor_fingerprint: Option<String>,
    done: bool,
}
impl Scan {
    pub fn new(
        epoch: String,
        prefix: String,
        connection: String,
        criteria: &Criteria,
    ) -> Result<Self, ScanError> {
        criteria
            .validate(&connection)
            .map_err(|_| ScanError::Invalid)?;
        if [&epoch, &prefix]
            .iter()
            .any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(ScanError::Invalid);
        }
        let mut queries = Vec::new();
        let plan = Plan::build(criteria, &mut queries)?;
        let sets = vec![BTreeSet::new(); queries.len()];
        Ok(Self {
            epoch,
            prefix,
            connection,
            plan,
            queries,
            sets,
            leaf: 0,
            pages: 0,
            items: 0,
            cursors: BTreeSet::new(),
            cursor_fingerprint: None,
            done: false,
        })
    }
    pub async fn advance(
        &mut self,
        reader: &dyn DetectionPort,
        connection: &TrackerConnection,
        limits: &ScanLimits,
    ) -> Result<ScanProgress, ScanError> {
        self.advance_cancellable(reader, connection, limits, None)
            .await
    }
    pub async fn advance_cancellable(
        &mut self,
        reader: &dyn DetectionPort,
        connection: &TrackerConnection,
        limits: &ScanLimits,
        stop: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<ScanProgress, ScanError> {
        limits.validate()?;
        if self.done {
            return Err(ScanError::Invalid);
        }
        for _ in 0..limits.pages_per_turn {
            if stop.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst)) {
                return Err(ScanError::Read);
            }
            if self.pages >= limits.max_pages {
                return Err(ScanError::Limit);
            }
            let request = DiscoveryRead {
                epoch: self.epoch.clone(),
                read: format!("{}-{}", self.prefix, self.pages),
                connection: self.connection.clone(),
                query: self.queries[self.leaf].clone(),
            };
            let page = match tokio::time::timeout(
                limits.deadline,
                reader.read(&request, connection),
            )
            .await
            {
                Ok(result) => result?,
                Err(_) => {
                    if !matches!(
                        tokio::time::timeout(limits.deadline, reader.cancel(&request)).await,
                        Ok(Ok(()))
                    ) {
                        return Err(ScanError::Uncertain);
                    }
                    return Err(ScanError::Deadline);
                }
            };
            self.pages += 1;
            self.items = self
                .items
                .checked_add(page.items.len())
                .ok_or(ScanError::Limit)?;
            if self.items > limits.max_items || page.items.len() > request.query.page.size as usize
            {
                return Err(ScanError::Limit);
            }
            let scope = connection.scope().map_err(|_| ScanError::Invalid)?;
            for issue in page.items {
                issue
                    .validate_connection(&self.connection)
                    .map_err(|_| ScanError::Invalid)?;
                if issue.provider != connection.provider() || issue.scope != scope {
                    return Err(ScanError::Invalid);
                }
                self.sets[self.leaf].insert(issue_identity(&issue));
            }
            match (page.completeness, page.continuation) {
                (Completeness::Complete, None) => {
                    self.leaf += 1;
                    self.cursors.clear();
                    self.cursor_fingerprint = None;
                    if self.leaf == self.queries.len() {
                        self.done = true;
                        return Ok(ScanProgress::Complete(self.plan.evaluate(&self.sets)));
                    }
                }
                (Completeness::More, Some(cursor)) => {
                    if cursor.opaque.is_empty()
                        || cursor.query_fingerprint.is_empty()
                        || !self.cursors.insert(cursor.opaque.clone())
                        || self
                            .cursor_fingerprint
                            .as_ref()
                            .is_some_and(|fp| fp != &cursor.query_fingerprint)
                    {
                        return Err(ScanError::Invalid);
                    }
                    self.cursor_fingerprint = Some(cursor.query_fingerprint.clone());
                    self.queries[self.leaf].page.continuation = Some(cursor);
                }
                (Completeness::Incomplete { .. }, _) => return Err(ScanError::Incomplete),
                _ => return Err(ScanError::Invalid),
            }
        }
        Ok(ScanProgress::Pending)
    }
}

/// A handy type for embeddings holding immutable connection snapshots.
pub type DetectionConnections = BTreeMap<String, TrackerConnection>;
