//! Durable native input admission, separate from runner transitions and receipts.
use super::{
    contracts::{OperationBinding, Sha256Digest},
    scope::ScopeReference,
};
use crate::runner::records::Result;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputAcceptance {
    Started,
    Queued,
    Handled,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputState {
    Admitting,
    Accepted { disposition: InputAcceptance },
    NeverWritten,
    Rejected,
    Unknown { reason: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeInput {
    pub version: u32,
    pub reference: String,
    pub scope: ScopeReference,
    pub payload: Sha256Digest,
    /// Native append-only history cursor captured before this input, not a cached
    /// last-assistant-text result. None means a proven empty initial history.
    pub history_cursor: Option<String>,
    pub observed: bool,
    pub state: InputState,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputIdentity {
    pub reference: String,
    pub scope: ScopeReference,
    pub payload: Sha256Digest,
}
impl NativeInput {
    pub fn identity(&self) -> InputIdentity {
        InputIdentity {
            reference: self.reference.clone(),
            scope: self.scope.clone(),
            payload: self.payload.clone(),
        }
    }
    pub fn verify(&self, binding: &OperationBinding) -> Result<()> {
        self.scope.verify(binding)?;
        if self.version != 1
            || self.reference.trim().is_empty()
            || self.reference.len() > 1024
            || self.reference.contains('\0')
            || self
                .history_cursor
                .as_ref()
                .is_some_and(|id| id.trim().is_empty() || id.len() > 1024 || id.contains('\0'))
            || matches!(&self.state,InputState::Unknown{reason} if reason.trim().is_empty()||reason.len()>1024)
            || (self.observed
                && matches!(
                    self.state,
                    InputState::NeverWritten
                        | InputState::Rejected
                        | InputState::Accepted {
                            disposition: InputAcceptance::Handled
                        }
                ))
        {
            return Err("invalid native input admission record".into());
        }
        Ok(())
    }
    pub fn transition(&mut self, next: InputState) -> Result<()> {
        let allowed = match (&self.state, &next) {
            (old, new) if old == new => true,
            (InputState::Admitting, _) => true,
            (
                InputState::Unknown { .. },
                InputState::Accepted { .. } | InputState::NeverWritten | InputState::Rejected,
            ) => true,
            _ => false,
        };
        if !allowed
            || (self.observed
                && matches!(
                    next,
                    InputState::NeverWritten
                        | InputState::Rejected
                        | InputState::Accepted {
                            disposition: InputAcceptance::Handled
                        }
                ))
        {
            return Err("contradictory immutable native input disposition".into());
        }
        self.state = next;
        Ok(())
    }
}
