//! Execution and coordination ports. No implementation in this module launches delivery work.
use super::records::*;
use crate::model::{SessionPolicy, Skill};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationKey {
    pub run: RunId,
    pub operation: OperationId,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RequestKind {
    Agent {
        agent: String,
        harness: String,
        instructions: String,
        /// Frozen declared outcomes, not destinations an adapter may invent.
        outcomes: Vec<String>,
        skills: BTreeMap<String, Arc<Skill>>,
        policy: SessionPolicy,
        session: SessionId,
    },
    Command {
        argv: Vec<String>,
    },
    // A consuming send permit and live credentials are never adapter-journal data.
    #[serde(skip)]
    Issue {
        dispatch: Box<super::issue_execution::IssueDispatch>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct DispatchRequest {
    pub key: OperationKey,
    pub visit: VisitId,
    pub epoch: u64,
    pub node: String,
    pub context: VisitContext,
    pub lineage: Vec<Branch>,
    pub kind: RequestKind,
}
/// Caller ownership is explicit; native attempt affinity is captured by the
/// adapter synchronously before it returns the owned control future.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionControl {
    pub key: OperationKey,
    pub epoch: u64,
}
impl ExecutionControl {
    pub fn validate(&self) -> Result<()> {
        if self.epoch == 0 {
            Err("execution control requires controller epoch".into())
        } else {
            Ok(())
        }
    }
}
impl DispatchRequest {
    pub fn control(&self) -> ExecutionControl {
        ExecutionControl {
            key: self.key.clone(),
            epoch: self.epoch,
        }
    }
}
pub type ControlFuture = PortFuture<'static, Evidence>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub key: OperationKey,
    pub visit: VisitId,
    pub epoch: u64,
    pub completion: Completion,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptAck {
    pub revision: u64,
    pub duplicate: bool,
}
#[derive(Debug)]
pub struct Delivery {
    pub observation: Observation,
    pub acknowledgement: oneshot::Sender<Result<ReceiptAck>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    NeverStarted,
    Running,
    Suspended,
    Completed(Completion),
    IssueCompleted {
        result: Box<crate::issues::SanitizedIssueResult>,
        external_started: bool,
    },
    Unknown(String),
}

/// Constructors are nonblocking/non-reentrant; I/O belongs in returned futures.
/// Start/reattach synchronously capture an admission ticket. Inspect/suspend take
/// explicit caller ownership and return OWNED futures bound to the native attempt
/// at construction, not a key lookup performed later. Stale calls must fail before
/// backend effects. Suspension synchronously fences the captured admission ticket.
/// A deferred old control cannot follow a newer continuation of the same operation.
/// Dropping a client future alone never proves backend quiescence.
pub trait ExecutionPort: Send + Sync {
    fn publish_issue(
        &self,
        _artifact: super::issue_files::IssueArtifact,
    ) -> super::issue_files::FileFuture<'_, String> {
        Box::pin(async { Err(super::issue_files::IssueFileError::NotConfigured) })
    }
    fn issue_binding(
        &self,
        _activation: &super::issue_bindings::IssueBindingActivation,
    ) -> Result<Option<crate::issues::IssueRef>> {
        Ok(None)
    }
    fn prepare_issue(
        &self,
        _input: super::issue_preparation::IssuePreparationInput,
    ) -> PortFuture<'_, super::issue_preparation::IssuePreparation> {
        Box::pin(async { Err("no explicit issue execution integration configured".into()) })
    }
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence>;
    fn inspect(&self, control: ExecutionControl) -> ControlFuture;
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence>;
    fn suspend(&self, control: ExecutionControl) -> ControlFuture;
    /// Typed issue recovery must not fall through to a command/harness executor.
    fn inspect_issue(
        &self,
        _prepared: super::issue_records::PreparedIssueRequest,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async {
            Ok(Evidence::Unknown(
                "no attributable issue execution evidence".into(),
            ))
        })
    }
    fn suspend_issue(
        &self,
        _prepared: super::issue_records::PreparedIssueRequest,
    ) -> PortFuture<'_, Evidence> {
        Box::pin(async {
            Ok(Evidence::Unknown(
                "issue cancellation cannot establish remote quiescence".into(),
            ))
        })
    }
    /// Only after the coordinator has durably recorded the typed result.
    fn issue_result_recorded(&self, _key: &OperationKey) {}
}
#[derive(Debug, Clone)]
pub struct TaskActivation {
    pub run: RunId,
    pub token: TokenId,
    pub node: String,
    pub inherited: VisitContext,
    pub lineage: Vec<Branch>,
}
/// This first-slice coordination seam must be nonblocking; no live Beads query is supplied.
pub trait ContextPort: Send + Sync {
    fn task(&self, activation: &TaskActivation) -> Result<Option<TaskId>>;
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}
pub struct MonotonicClock {
    origin: tokio::time::Instant,
}
impl Default for MonotonicClock {
    fn default() -> Self {
        Self {
            origin: tokio::time::Instant::now(),
        }
    }
}
impl Clock for MonotonicClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}
#[derive(Debug, Clone)]
pub struct HumanChoice {
    pub run: RunId,
    pub question: QuestionId,
    pub visit: VisitId,
    pub choice: String,
}
#[derive(Debug, Clone)]
pub enum Control {
    Pause,
    Resume,
    Tick,
    Reconcile,
    Choice(HumanChoice),
}
