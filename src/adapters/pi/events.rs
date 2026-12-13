//! Pi 1.6.1 event attribution. Streamed text is never a result. This machine does
//! not route a workflow and cannot establish whole-scope quiescence.
use super::profile::State;
use crate::{
    adapters::{
        contracts::ModelBinding,
        inputs::{InputAcceptance, InputIdentity, NativeInput},
    },
    runner::records::Result,
};
use serde_json::Value;
use std::{collections::BTreeSet, sync::Arc};
#[derive(Clone)]
pub struct TurnSnapshot {
    pub input: Option<InputIdentity>,
    pub sequence: u64,
    pub observed_input: bool,
    pub acceptance: Option<InputAcceptance>,
    pub agent_ended: bool,
    pub will_retry: bool,
    pub settled: Option<bool>,
    pub active_tools: usize,
    pub retrying: bool,
    pub compacting: bool,
    pub assistant: Option<Arc<Value>>,
    pub problem: Option<String>,
}
impl std::fmt::Debug for TurnSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnSnapshot")
            .field("sequence", &self.sequence)
            .field("observed_input", &self.observed_input)
            .field("acceptance", &self.acceptance)
            .field("settled", &self.settled)
            .field("active_tools", &self.active_tools)
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}
impl TurnSnapshot {
    /// A native candidate only. Strict outcome parsing AND matching managed-scope
    /// proof are still mandatory, even after this returns Some.
    pub fn candidate(&self) -> Option<Arc<Value>> {
        if self.problem.is_some()
            || !self.observed_input
            || !self.agent_ended
            || !matches!(
                self.acceptance,
                Some(InputAcceptance::Started | InputAcceptance::Queued)
            )
            || self.settled != Some(false)
            || self.active_tools != 0
            || self.retrying
            || self.compacting
        {
            return None;
        }
        self.assistant
            .as_ref()
            .filter(|message| message.get("stopReason").and_then(Value::as_str) == Some("stop"))
            .cloned()
    }
}
pub struct TurnEvents {
    message: Arc<str>,
    model: ModelBinding,
    tools: BTreeSet<String>,
    snapshot: TurnSnapshot,
}
impl TurnEvents {
    pub fn new(message: Arc<str>, model: ModelBinding) -> Self {
        Self {
            message,
            model,
            tools: BTreeSet::new(),
            snapshot: TurnSnapshot {
                input: None,
                sequence: 0,
                observed_input: false,
                acceptance: None,
                agent_ended: false,
                will_retry: false,
                settled: None,
                active_tools: 0,
                retrying: false,
                compacting: false,
                assistant: None,
                problem: None,
            },
        }
    }
    pub fn bind(&mut self, input: &NativeInput) -> Result<()> {
        if self.snapshot.input.is_some() || self.snapshot.sequence != 0 {
            return Err("Pi event attribution already bound or observed".into());
        }
        self.snapshot.input = Some(input.identity());
        Ok(())
    }
    pub fn snapshot(&self) -> TurnSnapshot {
        self.snapshot.clone()
    }
    pub fn problem(&mut self, reason: &str) {
        if self.snapshot.problem.is_none() {
            self.snapshot.problem = Some(reason.into());
        }
    }
    pub fn accepted(&mut self, disposition: InputAcceptance) -> Result<()> {
        if self
            .snapshot
            .acceptance
            .is_some_and(|old| old != disposition)
            || (disposition == InputAcceptance::Handled && self.snapshot.observed_input)
        {
            return Err("contradictory Pi prompt acceptance".into());
        }
        self.snapshot.acceptance = Some(disposition);
        Ok(())
    }
    /// True exactly once when the literal original user message is observed.
    pub fn observe(&mut self, event: Value) -> Result<bool> {
        self.snapshot.sequence = self
            .snapshot
            .sequence
            .checked_add(1)
            .ok_or("Pi event cursor exhausted")?;
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or("Pi event lacks type")?;
        let mut newly_observed = false;
        match kind {
            "extension_ui_request" => {
                return Err("Pi native UI request cannot expand frozen authority".into());
            }
            "message_end" => {
                let message = event.get("message").ok_or("Pi message_end lacks message")?;
                match message.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        if matches_text(message.get("content"), &self.message) {
                            if self.snapshot.observed_input {
                                return Err("duplicate original Pi input anchor".into());
                            }
                            if self.snapshot.acceptance == Some(InputAcceptance::Handled) {
                                return Err("handled Pi input unexpectedly started work".into());
                            }
                            self.snapshot.observed_input = true;
                            self.snapshot.assistant = None;
                            self.snapshot.settled = None;
                            self.snapshot.agent_ended = false;
                            newly_observed = true;
                        } else if self.snapshot.observed_input {
                            return Err("foreign user input entered owned Pi operation".into());
                        }
                    }
                    Some("assistant") if self.snapshot.observed_input => {
                        if message.get("provider").and_then(Value::as_str)
                            != Some(&self.model.provider)
                            || message.get("model").and_then(Value::as_str)
                                != Some(&self.model.model)
                            || !message.get("content").is_some_and(Value::is_array)
                            || message.get("timestamp").and_then(Value::as_u64).is_none()
                            || !matches!(
                                message.get("stopReason").and_then(Value::as_str),
                                Some(
                                    "stop"
                                        | "length"
                                        | "toolUse"
                                        | "error"
                                        | "aborted"
                                        | "deferred"
                                )
                            )
                        {
                            return Err("incompatible attributable Pi assistant message".into());
                        }
                        self.snapshot.assistant = Some(Arc::new(message.clone()));
                        self.snapshot.settled = None;
                        self.snapshot.agent_ended = false;
                    }
                    Some(_) => {}
                    None => return Err("Pi message lacks role".into()),
                }
            }
            "agent_start" | "turn_start" => {
                self.snapshot.agent_ended = false;
                self.snapshot.settled = None;
            }
            "agent_end" if self.snapshot.observed_input => {
                self.snapshot.agent_ended = true;
                self.snapshot.will_retry = event
                    .get("willRetry")
                    .and_then(Value::as_bool)
                    .ok_or("Pi agent_end lacks retry disposition")?;
                // Never infer settlement from this lower-level event.
                self.snapshot.settled = None;
            }
            "auto_retry_start" => {
                self.snapshot.retrying = true;
                self.snapshot.settled = None;
            }
            "auto_retry_end" => {
                self.snapshot.retrying = false;
            }
            "auto_compaction_start" => {
                self.snapshot.compacting = true;
                self.snapshot.settled = None;
            }
            "auto_compaction_end" => {
                self.snapshot.compacting = false;
            }
            "tool_execution_start" if self.snapshot.observed_input => {
                let id = tool_id(&event)?;
                if self.tools.len() >= 128 || !self.tools.insert(id.to_owned()) {
                    return Err("Pi tool identity capacity/uniqueness violation".into());
                }
                self.snapshot.settled = None;
                self.snapshot.agent_ended = false;
            }
            "tool_execution_end" if self.snapshot.observed_input => {
                if !self.tools.remove(tool_id(&event)?) {
                    return Err("unmatched Pi tool completion".into());
                }
            }
            "agent_settled" if self.snapshot.observed_input => {
                let aborted = event
                    .get("aborted")
                    .and_then(Value::as_bool)
                    .ok_or("Pi settled event lacks abort disposition")?;
                if !self.tools.is_empty() || self.snapshot.retrying || self.snapshot.compacting {
                    return Err("Pi settlement contradicts active native work".into());
                }
                self.snapshot.settled = Some(aborted);
                self.snapshot.will_retry = false;
            }
            _ => {} // Deltas/progress/cached pre-anchor messages have no result authority.
        }
        self.snapshot.active_tools = self.tools.len();
        Ok(newly_observed)
    }
    /// State probes can prove idle/correlated identity, not business completion.
    pub fn compatible_idle(&self, state: &State) -> bool {
        self.snapshot.problem.is_none()
            && !state.is_streaming
            && !state.is_compacting
            && state.pending_message_count == 0
            && self.tools.is_empty()
            && !self.snapshot.retrying
            && !self.snapshot.compacting
    }
}
fn matches_text(content: Option<&Value>, expected: &str) -> bool {
    match content {
        Some(Value::String(text)) => text == expected,
        Some(Value::Array(blocks)) if blocks.len() == 1 => {
            blocks[0].get("type").and_then(Value::as_str) == Some("text")
                && blocks[0].get("text").and_then(Value::as_str) == Some(expected)
        }
        _ => false,
    }
}
fn tool_id(event: &Value) -> Result<&str> {
    event
        .get("toolCallId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 1024 && !id.contains('\0'))
        .ok_or_else(|| "invalid Pi tool identity".into())
}
