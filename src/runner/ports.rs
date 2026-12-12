//! Execution and coordination ports. No implementation in this module launches delivery work.
use super::records::*;
use crate::model::{SessionPolicy, Skill};
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OperationKey {
    pub run: RunId,
    pub operation: OperationId,
}
#[derive(Debug, Clone, PartialEq)]
pub enum RequestKind {
    Agent {
        agent: String,
        harness: String,
        instructions: String,
        skills: BTreeMap<String, Arc<Skill>>,
        policy: SessionPolicy,
        session: SessionId,
    },
    Command {
        argv: Vec<String>,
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
    Unknown(String),
}

pub trait ExecutionPort: Send + Sync {
    fn start(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence>;
    fn inspect(&self, key: OperationKey) -> PortFuture<'_, Evidence>;
    fn reattach(
        &self,
        request: DispatchRequest,
        events: mpsc::Sender<Delivery>,
    ) -> PortFuture<'_, Evidence>;
    fn suspend(&self, key: OperationKey) -> PortFuture<'_, Evidence>;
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
