//! Bounded **agent connection** recovery, never a business-operation retry loop.
//! Callback implementations are trusted: a pre-admission failure must establish
//! that no workflow prompt was accepted and all partial connection work is owned.
//! Cancellation or deadline during an attempt is uncertain, not quiescence proof.
use super::contracts::{LaunchBinding, OperationBinding};
use crate::runner::ports::{DispatchRequest, RequestKind};
use std::{future::Future, time::Duration};
use tokio::sync::watch;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectDisposition {
    PreAdmissionTransient,
    PreAdmissionPermanent,
    Uncertain,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub disposition: ConnectDisposition,
    pub reason: &'static str,
}
fn error(disposition: ConnectDisposition, reason: &'static str) -> ConnectError {
    ConnectError {
        disposition,
        reason,
    }
}
#[derive(Debug, Clone)]
pub struct ConnectionPolicy {
    pub max_retries: u32,
    pub total_deadline: Duration,
    pub backoff: Duration,
    pub max_backoff: Duration,
}
impl Default for ConnectionPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            total_deadline: Duration::from_secs(10),
            backoff: Duration::from_millis(100),
            max_backoff: Duration::from_millis(500),
        }
    }
}
impl ConnectionPolicy {
    fn validate(&self) -> std::result::Result<(), ConnectError> {
        if self.max_retries > 32
            || self.total_deadline.is_zero()
            || self.backoff.is_zero()
            || self.max_backoff < self.backoff
            || tokio::time::Instant::now()
                .checked_add(self.total_deadline)
                .is_none()
        {
            return Err(error(
                ConnectDisposition::PreAdmissionPermanent,
                "invalid connection-recovery bounds",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct ConnectionAttempt {
    pub binding: OperationBinding,
    pub ordinal: u32,
}
/// The factory may set up/inspect a connection, but must not submit the workflow
/// prompt or retry a command. It must classify ambiguous prior acceptance as
/// Uncertain. The same immutable operation binding accompanies every attempt.
pub async fn connect_agent<T, F, Fut>(
    request: &DispatchRequest,
    launch: &LaunchBinding,
    policy: ConnectionPolicy,
    mut stop: watch::Receiver<bool>,
    mut factory: F,
) -> std::result::Result<T, ConnectError>
where
    F: FnMut(ConnectionAttempt) -> Fut,
    Fut: Future<Output = std::result::Result<T, ConnectError>>,
{
    policy.validate()?;
    if !matches!(request.kind, RequestKind::Agent { .. }) {
        return Err(error(
            ConnectDisposition::PreAdmissionPermanent,
            "command execution cannot use connection retries",
        ));
    }
    let binding = OperationBinding::bind(request, launch).map_err(|_| {
        error(
            ConnectDisposition::PreAdmissionPermanent,
            "invalid immutable agent connection binding",
        )
    })?;
    let deadline = tokio::time::Instant::now() + policy.total_deadline;
    for ordinal in 0..=policy.max_retries {
        if *stop.borrow() {
            return Err(error(
                ConnectDisposition::PreAdmissionPermanent,
                "connection recovery cancelled before admission",
            ));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(error(
                ConnectDisposition::PreAdmissionPermanent,
                "connection deadline exhausted before admission",
            ));
        }
        let attempt = factory(ConnectionAttempt {
            binding: binding.clone(),
            ordinal,
        });
        let result = tokio::select! {biased;
            _=async {let _=stop.wait_for(|value|*value).await;}=>return Err(error(ConnectDisposition::Uncertain,"in-flight connection cancelled; inspect original scope")),
            result=tokio::time::timeout_at(deadline,attempt)=>result.map_err(|_|error(ConnectDisposition::Uncertain,"in-flight connection deadline; inspect original scope"))?,
        };
        match result {
            Ok(value) => return Ok(value),
            Err(failure)
                if failure.disposition == ConnectDisposition::PreAdmissionTransient
                    && ordinal < policy.max_retries => {}
            Err(failure) => return Err(failure),
        }
        let delay = policy
            .backoff
            .checked_mul(1u32.checked_shl(ordinal).unwrap_or(u32::MAX))
            .unwrap_or(policy.max_backoff)
            .min(policy.max_backoff);
        let until = tokio::time::Instant::now()
            .checked_add(delay)
            .unwrap_or(deadline)
            .min(deadline);
        tokio::select! {biased;
            _=async {let _=stop.wait_for(|value|*value).await;}=>return Err(error(ConnectDisposition::PreAdmissionPermanent,"connection recovery cancelled during backoff")),
            _=tokio::time::sleep_until(until)=>{},
        }
    }
    unreachable!("bounded attempts always return")
}
