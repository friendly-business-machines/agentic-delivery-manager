//! Explicit foreground composition. No CLI, daemon, claim service, or live fallback.
use super::{StopHandle, catalog::*, discovery::*, polling::*, startup::*, stop::STOPPED};
use crate::{
    model::ResolvedFactory,
    run_store::CloseObserver,
    runner::{Handle, Options, Runner, ports::*, records::*},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::task::JoinHandle;

pub struct ExecutionSetup {
    pub executor: Arc<dyn ExecutionPort>,
    pub contexts: Arc<dyn ContextPort>,
    pub clock: Arc<dyn Clock>,
    pub options: Options,
}
/// Prepare from the accepted frozen header, not rediscovered sources. The host
/// explicitly chooses adapters, scopes, workspace and credential authority.
pub trait ExecutionFactory: Send + Sync {
    fn prepare<'a>(&'a self, activation: &'a Activation) -> PortFuture<'a, ExecutionSetup>;
}
#[derive(Debug, Clone)]
pub struct ForegroundLimits {
    pub polling: PollingLimits,
    pub active_runs: usize,
    pub shutdown_deadline: Duration,
}
impl Default for ForegroundLimits {
    fn default() -> Self {
        Self {
            polling: PollingLimits::default(),
            active_runs: 8,
            shutdown_deadline: Duration::from_secs(30),
        }
    }
}
pub struct ForegroundTurn {
    pub poll: PollEvent,
    pub accepted: Vec<String>,
    pub started: Vec<String>,
    pub finished: Vec<String>,
}
struct Running {
    handle: Handle,
    task: JoinHandle<Result<()>>,
    closed: CloseObserver,
}
pub struct Foreground {
    catalog: Catalog,
    factory: Arc<ResolvedFactory>,
    epoch: u64,
    poller: Poller,
    reader: Arc<dyn DetectionPort>,
    executions: Arc<dyn ExecutionFactory>,
    runs: PathBuf,
    active: BTreeMap<String, Running>,
    limits: ForegroundLimits,
    startup_failures: StartupFailures,
}
impl Foreground {
    pub async fn start(
        catalog: Catalog,
        factory: Arc<ResolvedFactory>,
        runs: &Path,
        reader: Arc<dyn DetectionPort>,
        executions: Arc<dyn ExecutionFactory>,
        limits: ForegroundLimits,
    ) -> Result<Self> {
        if limits.active_runs == 0
            || limits.active_runs > 64
            || limits.shutdown_deadline.is_zero()
            || tokio::time::Instant::now()
                .checked_add(limits.shutdown_deadline)
                .is_none()
        {
            return Err("foreground limits must be positive and bounded".into());
        }
        limits
            .polling
            .validate()
            .map_err(|e| format!("invalid polling configuration: {e:?}"))?;
        let epoch = catalog.start_epoch(factory.clone()).await?;
        let poller = Poller::with_stop(
            factory.clone(),
            catalog.epoch_identity(epoch).await?,
            limits.polling.clone(),
            catalog.stop_handle(),
        )
        .map_err(|e| format!("invalid polling configuration: {e:?}"))?;
        Ok(Self {
            catalog,
            factory,
            epoch,
            poller,
            reader,
            executions,
            runs: runs.into(),
            active: BTreeMap::new(),
            limits,
            startup_failures: StartupFailures::default(),
        })
    }
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    pub fn stop_handle(&self) -> StopHandle {
        self.poller.stop_handle()
    }
    pub fn execution(&self, activation: &str) -> Option<Handle> {
        self.active.get(activation).map(|r| r.handle.clone())
    }
    pub fn poll_now(&mut self) {
        self.poller.poll_now();
    }
    pub fn startup_failures(&self) -> StartupFailures {
        self.startup_failures.clone()
    }
    pub async fn invoke(
        &self,
        workflow: &str,
        trigger: &str,
        invocation: &str,
        issue: Option<crate::issues::IssueRef>,
    ) -> Result<Activation> {
        if self.stop_handle().is_requested() {
            return Err(STOPPED.into());
        }
        self.catalog
            .invoke(
                self.epoch,
                self.factory.clone(),
                workflow.into(),
                trigger.into(),
                invocation.into(),
                issue,
            )
            .await
    }
    async fn reap(&mut self) -> Result<Vec<String>> {
        let done: Vec<_> = self
            .active
            .iter()
            .filter(|(_, r)| {
                matches!(r.handle.status().view.state.phase, Phase::Completed { .. })
                    || r.task.is_finished()
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut finished = Vec::new();
        for id in done {
            let running = self.active.remove(&id).unwrap();
            if !matches!(
                running.handle.status().view.state.phase,
                Phase::Completed { .. }
            ) {
                let result = running
                    .task
                    .await
                    .map_err(|_| "execution controller terminated unexpectedly")?;
                return Err(result
                    .err()
                    .unwrap_or_else(|| "execution controller stopped before completion".into()));
            }
            if !running.task.is_finished() {
                running.handle.shutdown().await?;
            }
            running
                .task
                .await
                .map_err(|_| "execution controller task failed")??;
            running.closed.wait().await?;
            self.catalog.record_finished(&id, &self.runs).await?;
            finished.push(id);
        }
        Ok(finished)
    }
    async fn start_pending(&mut self) -> Result<Vec<String>> {
        let mut started = Vec::new();
        if self.stop_handle().is_requested() {
            return Ok(started);
        }
        for accepted in self.catalog.pending(100).await? {
            if self.active.len() >= self.limits.active_runs || self.stop_handle().is_requested() {
                break;
            }
            if self.active.contains_key(&accepted.id) {
                continue;
            }
            let setup = self.executions.prepare(&accepted).await?;
            if self.stop_handle().is_requested() {
                break;
            }
            let store = self
                .catalog
                .prepare_run(&accepted.id, &self.runs, &self.startup_failures)
                .await?;
            let closed = store.closed();
            if self.stop_handle().is_requested() {
                store.close().await?;
                break;
            }
            self.catalog.running(&accepted).await?;
            if self.stop_handle().is_requested() {
                store.close().await?;
                break;
            }
            let (handle, task) = Runner::spawn(
                store,
                setup.executor,
                setup.contexts,
                setup.clock,
                setup.options,
            )?;
            started.push(accepted.id.clone());
            self.active.insert(
                accepted.id,
                Running {
                    handle,
                    task,
                    closed,
                },
            );
        }
        Ok(started)
    }
    /// A bounded scheduling turn. Callers retain the foreground lifetime and must
    /// explicitly shut down; dropping this object is not a clean-stop acknowledgement.
    pub async fn step(&mut self) -> Result<ForegroundTurn> {
        let finished = self.reap().await?;
        let mut started = self.start_pending().await?;
        let mut poll = self.poller.step(self.reader.as_ref()).await;
        let mut accepted_ids = Vec::new();
        match &poll {
            PollEvent::Complete {
                workflow,
                trigger,
                matching,
            } => {
                if !self.stop_handle().is_requested() {
                    match self
                        .catalog
                        .observe(
                            self.epoch,
                            self.factory.clone(),
                            workflow.clone(),
                            trigger.clone(),
                            matching.clone(),
                        )
                        .await
                    {
                        Ok(accepted) => accepted_ids = accepted.into_iter().map(|a| a.id).collect(),
                        Err(error) if error == STOPPED => poll = PollEvent::Stopped,
                        Err(error)
                            if error
                                == "trigger pending capacity saturated; observation not consumed"
                                || error == "trigger observation capacity exceeded" =>
                        {
                            self.catalog
                                .discovery_status(
                                    self.epoch,
                                    workflow.clone(),
                                    trigger.clone(),
                                    ScanError::Limit,
                                )
                                .await?;
                            poll = PollEvent::Degraded {
                                workflow: workflow.clone(),
                                trigger: trigger.clone(),
                                reason: ScanError::Limit,
                            };
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            PollEvent::Degraded {
                workflow,
                trigger,
                reason,
            } => {
                self.catalog
                    .discovery_status(self.epoch, workflow.clone(), trigger.clone(), *reason)
                    .await?
            }
            _ => (),
        }
        started.extend(self.start_pending().await?);
        if self.stop_handle().is_requested() {
            poll = PollEvent::Stopped;
        }
        Ok(ForegroundTurn {
            poll,
            accepted: accepted_ids,
            started,
            finished,
        })
    }
    pub async fn run(mut self) -> Result<()> {
        loop {
            match self.step().await {
                Ok(turn) if turn.poll == PollEvent::Stopped => break,
                Ok(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => {
                    let shutdown = self.shutdown().await;
                    return Err(format!(
                        "foreground stopped: {error}; shutdown: {}",
                        shutdown.err().unwrap_or_else(|| "confirmed".into())
                    ));
                }
            }
        }
        self.shutdown().await
    }
    pub async fn shutdown(mut self) -> Result<()> {
        self.poller.request_stop();
        let mut problems = Vec::new();
        for (id, mut running) in std::mem::take(&mut self.active) {
            // One per-run budget covers the request, controller join and storage
            // closure, including a handle already closed by another stop request.
            let deadline = tokio::time::Instant::now() + self.limits.shutdown_deadline;
            match tokio::time::timeout_at(deadline, running.handle.shutdown()).await {
                Ok(Ok(_)) => (),
                Ok(Err(_)) => problems.push(format!("{id}: shutdown requires reconciliation")),
                Err(_) => {
                    problems.push(format!("{id}: shutdown deadline; quiescence unconfirmed"));
                    running.task.abort();
                }
            }
            match tokio::time::timeout_at(deadline, &mut running.task).await {
                Ok(Ok(Ok(()))) => (),
                Ok(_) => problems.push(format!("{id}: execution controller ended uncleanly")),
                Err(_) => {
                    running.task.abort();
                    problems.push(format!(
                        "{id}: controller join deadline; quiescence unconfirmed"
                    ));
                }
            }
            if !matches!(
                tokio::time::timeout_at(deadline, running.closed.wait()).await,
                Ok(Ok(()))
            ) {
                problems.push(format!("{id}: storage closure unconfirmed"));
            }
        }
        if !matches!(
            tokio::time::timeout(self.limits.shutdown_deadline, self.reader.settle()).await,
            Ok(Ok(()))
        ) {
            problems.push("discovery scopes require reconciliation; clean stop unconfirmed".into());
        }
        self.catalog.close().await?;
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}
