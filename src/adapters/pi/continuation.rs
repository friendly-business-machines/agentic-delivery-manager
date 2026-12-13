//! A continuation is a new native admission, never a replay of the initial input.
//! History proves retained input only; independent scope/native stop proof is mandatory.
use crate::{
    adapters::{
        inputs::{InputAcceptance, InputState, NativeInput},
        ledger::{NativeBinding, OperationRecord},
        lifecycle::StopProof,
        pi::sessions::HistorySeal,
    },
    runner::records::*,
};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuationAttempt {
    pub version: u32,
    pub predecessor: StopProof,
    pub history: HistorySeal,
    pub input: Option<NativeInput>,
}
pub(crate) fn accepted(input: &NativeInput) -> bool {
    input.observed
        && matches!(
            input.state,
            InputState::Accepted {
                disposition: InputAcceptance::Started | InputAcceptance::Queued
            }
        )
}
pub(crate) fn matches_native(input: &NativeInput, native: &NativeBinding) -> bool {
    input.scope == native.scope
        && native.request_reference.as_deref() == Some(input.reference.as_str())
        && native.session.is_some()
        && native.session_file.is_some()
}
impl OperationRecord {
    pub fn current_input(&self) -> Option<&NativeInput> {
        if let Some(attempt) = self.continuations.last() {
            attempt.input.as_ref()
        } else {
            self.initial_input.as_ref()
        }
    }
    pub(crate) fn current_input_slot(&mut self) -> &mut Option<NativeInput> {
        if let Some(attempt) = self.continuations.last_mut() {
            &mut attempt.input
        } else {
            &mut self.initial_input
        }
    }
    pub(crate) fn history_baseline(&self) -> Option<&HistorySeal> {
        self.pi_session.as_ref().and_then(|lease| {
            lease
                .checkpoint
                .as_ref()
                .or_else(|| self.continuations.last().map(|attempt| &attempt.history))
                .or(lease.baseline.as_ref())
        })
    }
    pub(crate) fn verify_continuations(&self) -> Result<()> {
        if (!self.continuations.is_empty() && self.pi_session.is_none())
            || self.continuations.len() > 32
            || (self.version == 1 && !self.continuations.is_empty())
            || (self.version == 2 && self.continuations.is_empty())
        {
            return Err("invalid bounded continuation record version/history".into());
        }
        let mut scopes = std::collections::BTreeSet::new();
        let mut previous = self.initial_input.as_ref();
        let mut sealed = 0;
        for attempt in &self.continuations {
            if attempt.version != 1
                || attempt.predecessor.validate_identity(&self.binding)? != Some(true)
                || attempt.history.bytes <= sealed
                || attempt.history.entries == 0
                || attempt.history.bytes > super::sessions::HistoryLimits::default().bytes as u64
                || attempt.history.entries
                    > super::sessions::HistoryLimits::default().entries as u64
                || attempt
                    .history
                    .leaf
                    .as_ref()
                    .is_none_or(|leaf| leaf.is_empty() || leaf.len() > 1024)
            {
                return Err("continuation lacks original quiescent/resumable input history".into());
            }
            let native = attempt
                .predecessor
                .native
                .native
                .as_ref()
                .ok_or("continuation lacks retired native identity")?;
            let input = previous.ok_or("continuation lacks predecessor input")?;
            if !accepted(input)
                || !matches_native(input, native)
                || !scopes.insert((&native.scope.instance, &native.scope.native_generation))
            {
                return Err(
                    "continuation input/scope chain changed or repeats a generation".into(),
                );
            }
            if let Some(lease) = &self.pi_session
                && (native.session.as_ref() != Some(&lease.plan.native_id)
                    || native.session_file.as_ref() != Some(&lease.plan.file()))
            {
                return Err("continuation changed original Pi session".into());
            }
            previous = attempt.input.as_ref();
            sealed = attempt.history.bytes;
        }
        if let Some(scope) = &self.scope
            && scopes.contains(&(&scope.instance, &scope.native_generation))
        {
            return Err("continuation reused a retired native generation".into());
        }
        Ok(())
    }
}
