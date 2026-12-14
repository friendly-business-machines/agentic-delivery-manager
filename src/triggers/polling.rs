//! Fair foreground scan turns. Poll results are observations, not execution policy.
use super::{StartingTrigger, StopHandle, discovery::*};
use crate::{issues::IssueRef, model::ResolvedFactory};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

#[derive(Debug, Clone)]
pub struct PollingLimits {
    pub scan: ScanLimits,
    pub interval: Duration,
    pub max_backoff: Duration,
    pub max_rules: usize,
}
impl Default for PollingLimits {
    fn default() -> Self {
        Self {
            scan: ScanLimits::default(),
            interval: Duration::from_secs(10),
            max_backoff: Duration::from_secs(300),
            max_rules: 1024,
        }
    }
}
impl PollingLimits {
    pub(crate) fn validate(&self) -> Result<(), ScanError> {
        self.scan.validate()?;
        if self.interval.is_zero()
            || self.max_backoff < self.interval
            || self.max_rules == 0
            || tokio::time::Instant::now()
                .checked_add(self.max_backoff)
                .is_none()
        {
            return Err(ScanError::Limit);
        }
        Ok(())
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum PollEvent {
    Idle,
    Stopped,
    Progress {
        workflow: String,
        trigger: String,
    },
    Complete {
        workflow: String,
        trigger: String,
        matching: BTreeSet<IssueRef>,
    },
    Degraded {
        workflow: String,
        trigger: String,
        reason: ScanError,
    },
}
struct Rule {
    workflow: String,
    trigger: StartingTrigger,
    scan: Option<Scan>,
    due: tokio::time::Instant,
    failures: u32,
}
pub struct Poller {
    factory: Arc<ResolvedFactory>,
    epoch: String,
    serial: u64,
    rules: Vec<Rule>,
    cursor: usize,
    limits: PollingLimits,
    stop: StopHandle,
}
impl Poller {
    pub fn new(
        factory: Arc<ResolvedFactory>,
        epoch: String,
        limits: PollingLimits,
    ) -> Result<Self, ScanError> {
        Self::with_stop(factory, epoch, limits, StopHandle::default())
    }
    pub(crate) fn with_stop(
        factory: Arc<ResolvedFactory>,
        epoch: String,
        limits: PollingLimits,
        stop: StopHandle,
    ) -> Result<Self, ScanError> {
        limits.validate()?;
        if factory.schema_version != 3 || epoch.is_empty() || epoch.len() > 128 {
            return Err(ScanError::Invalid);
        }
        let mut rules = Vec::new();
        for (workflow, sourced) in &factory.workflows {
            super::validate_triggers(
                &sourced.graph.triggers,
                factory.schema_version,
                sourced.graph.backlog,
                &factory.issue_trackers,
            )
            .map_err(|_| ScanError::Invalid)?;
            for trigger in &sourced.graph.triggers {
                if matches!(trigger, StartingTrigger::Issue { .. }) {
                    if rules.len() == limits.max_rules {
                        return Err(ScanError::Limit);
                    }
                    rules.push(Rule {
                        workflow: workflow.clone(),
                        trigger: trigger.clone(),
                        scan: None,
                        due: tokio::time::Instant::now(),
                        failures: 0,
                    });
                }
            }
        }
        Ok(Self {
            factory,
            epoch,
            serial: 0,
            rules,
            cursor: 0,
            limits,
            stop,
        })
    }
    pub fn stop_handle(&self) -> StopHandle {
        self.stop.clone()
    }
    /// Explicit host scheduling hint; it does not bypass matching or acceptance.
    pub fn poll_now(&mut self) {
        let now = tokio::time::Instant::now();
        for rule in &mut self.rules {
            rule.due = now;
        }
    }
    pub fn request_stop(&self) {
        self.stop.request_stop();
    }
    /// At most one native page call is in flight in this foreground controller;
    /// each turn has finite page work and advances the round-robin cursor.
    pub async fn step(&mut self, reader: &dyn DetectionPort) -> PollEvent {
        if self.stop.is_requested() {
            return PollEvent::Stopped;
        }
        let Some(index) = (0..self.rules.len())
            .map(|i| (self.cursor + i) % self.rules.len())
            .find(|i| self.rules[*i].due <= tokio::time::Instant::now())
        else {
            return PollEvent::Idle;
        };
        self.cursor = (index + 1) % self.rules.len();
        let rule = &mut self.rules[index];
        let StartingTrigger::Issue {
            id,
            tracker,
            criteria,
            ..
        } = &rule.trigger
        else {
            unreachable!()
        };
        let workflow = rule.workflow.clone();
        let trigger = id.clone();
        let result = if let Some(connection) = self.factory.issue_trackers.get(tracker) {
            if rule.scan.is_none() {
                let Some(serial) = self.serial.checked_add(1) else {
                    return PollEvent::Degraded {
                        workflow,
                        trigger,
                        reason: ScanError::Limit,
                    };
                };
                self.serial = serial;
                match Scan::new(
                    self.epoch.clone(),
                    format!("scan-{serial}"),
                    tracker.clone(),
                    criteria,
                ) {
                    Ok(scan) => rule.scan = Some(scan),
                    Err(reason) => {
                        return PollEvent::Degraded {
                            workflow,
                            trigger,
                            reason,
                        };
                    }
                }
            }
            rule.scan
                .as_mut()
                .unwrap()
                .advance_cancellable(
                    reader,
                    connection,
                    &self.limits.scan,
                    Some(self.stop.flag()),
                )
                .await
        } else {
            Err(ScanError::Invalid)
        };
        if self.stop.is_requested() {
            return PollEvent::Stopped;
        }
        match result {
            Ok(ScanProgress::Complete(matching)) => {
                rule.scan = None;
                rule.failures = 0;
                rule.due = tokio::time::Instant::now() + self.limits.interval;
                PollEvent::Complete {
                    workflow,
                    trigger,
                    matching,
                }
            }
            Ok(ScanProgress::Pending) => PollEvent::Progress { workflow, trigger },
            Err(reason) => {
                rule.scan = None;
                rule.failures = rule.failures.saturating_add(1);
                let delay = self
                    .limits
                    .interval
                    .saturating_mul(1u32 << rule.failures.min(16))
                    .min(self.limits.max_backoff);
                rule.due = tokio::time::Instant::now() + delay;
                PollEvent::Degraded {
                    workflow,
                    trigger,
                    reason,
                }
            }
        }
    }
}
