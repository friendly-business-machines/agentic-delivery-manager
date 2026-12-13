//! Evidence required before a completion can become replayable. These records are
//! supplied by trusted native/scope observers, not parsed directly from model prose.
use super::{
    ledger::OperationRecord,
    scope::{ScopeObservation, ScopeState},
};
use crate::{
    decisions::SignalNumber,
    runner::records::{Completion, Result},
};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeTerminal {
    AgentSettled {
        request_reference: String,
        aborted: bool,
    },
    CommandExit {
        exit: i32,
    },
    CommandSignal {
        signal: SignalNumber,
        core_dumped: bool,
    },
    LaunchFailure,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionProof {
    pub scope: ScopeObservation,
    pub terminal: NativeTerminal,
}
impl CompletionProof {
    pub fn verify(&self, record: &OperationRecord, completion: &Completion) -> Result<()> {
        self.scope.scope.verify(&record.binding)?;
        if record.scope.as_ref() != Some(&self.scope.scope)
            || !(matches!(self.scope.state, ScopeState::Quiescent { .. })
                || (self.scope.state == ScopeState::NeverAdmitted
                    && matches!(self.terminal, NativeTerminal::LaunchFailure)))
        {
            return Err("completion lacks matching operation-wide quiescence evidence".into());
        }
        let matches = match (&self.terminal, completion) {
            (
                NativeTerminal::AgentSettled {
                    request_reference,
                    aborted: false,
                },
                Completion::Agent { .. },
            ) => {
                !request_reference.trim().is_empty()
                    && record.native.as_ref().is_some_and(|native| {
                        native.session.is_some()
                            && native.request_reference.as_ref() == Some(request_reference)
                    })
            }
            (NativeTerminal::CommandExit { exit: a }, Completion::Command { exit: Some(b) }) => {
                a == b && record.native.as_ref().is_some_and(|n| n.process.is_some())
            }
            (
                NativeTerminal::CommandSignal {
                    signal: a,
                    core_dumped: ac,
                },
                Completion::CommandSignaled {
                    signal: b,
                    core_dumped: bc,
                },
            ) => a == b && ac == bc && record.native.as_ref().is_some_and(|n| n.process.is_some()),
            (NativeTerminal::LaunchFailure, Completion::Command { exit: None }) => {
                record.native.is_none()
            }
            _ => false,
        };
        if !matches {
            return Err("completion differs from attributable native terminal evidence".into());
        }
        Ok(())
    }
}
