//! Strict business-result validation, distinct from native acceptance/settlement.
use super::events::TurnSnapshot;
use crate::{
    adapters::{
        inputs::{InputAcceptance, InputIdentity, InputState},
        ledger::OperationRecord,
        receipts::{CompletionProof, NativeTerminal},
        scope::ScopeObservation,
    },
    run_store,
    runner::{
        ports::{DispatchRequest, RequestKind},
        records::*,
    },
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
pub const MAX_OUTCOME_BYTES: usize = 64 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    run: RunId,
    operation: OperationId,
    visit: VisitId,
    outcome: String,
}
/// An envelope parsed before settlement, not permission to advance. Retains the
/// exact authoritative message instance so later automatic turns invalidate it.
pub struct OutcomeCandidate {
    input: InputIdentity,
    assistant: Arc<Value>,
    completion: Completion,
}
impl std::fmt::Debug for OutcomeCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OutcomeCandidate([private native result])")
    }
}
fn input(record: &OperationRecord, snapshot: &TurnSnapshot) -> Result<InputIdentity> {
    let input = record
        .current_input()
        .ok_or("Pi result lacks durable input admission")?;
    if !input.observed
        || !matches!(
            input.state,
            InputState::Accepted {
                disposition: InputAcceptance::Started | InputAcceptance::Queued
            }
        )
        || !snapshot.observed_input
        || snapshot.problem.is_some()
        || snapshot.input.as_ref() != Some(&input.identity())
        || snapshot.acceptance
            != match input.state {
                InputState::Accepted { disposition } => Some(disposition),
                _ => None,
            }
        || record.scope.as_ref() != Some(&input.scope)
        || !record.native.as_ref().is_some_and(|native| {
            native.scope == input.scope
                && native.request_reference.as_deref() == Some(input.reference.as_str())
                && native.session.is_some()
                && native.session_file.is_some()
        })
    {
        return Err("Pi result lacks matching attributable accepted input".into());
    }
    Ok(input.identity())
}
impl OutcomeCandidate {
    /// Call outside service/controller locks (or on a blocking worker): immutable
    /// binding verification may hash large captured resources. No mutable sources
    /// or session files are read, and no model request is made.
    pub fn parse(
        request: &DispatchRequest,
        record: &OperationRecord,
        snapshot: &TurnSnapshot,
    ) -> Result<Self> {
        record.binding.verify(request, &record.launch)?;
        let RequestKind::Agent { outcomes, .. } = &request.kind else {
            return Err("Pi outcome requires agent intent".into());
        };
        let identity = input(record, snapshot)?;
        let assistant = snapshot
            .assistant
            .clone()
            .ok_or("Pi has no authoritative assistant result")?;
        let model = record
            .launch
            .model
            .as_ref()
            .ok_or("Pi outcome lacks model binding")?;
        if assistant.get("role").and_then(Value::as_str) != Some("assistant")
            || assistant.get("stopReason").and_then(Value::as_str) != Some("stop")
            || assistant.get("provider").and_then(Value::as_str) != Some(model.provider.as_str())
            || assistant.get("model").and_then(Value::as_str) != Some(model.model.as_str())
            || assistant.get("timestamp").and_then(Value::as_u64).is_none()
        {
            return Err("Pi assistant result is incomplete, unsuccessful or foreign".into());
        }
        let blocks = assistant
            .get("content")
            .and_then(Value::as_array)
            .ok_or("Pi final result lacks content blocks")?;
        let mut text = String::new();
        let mut count = 0usize;
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("thinking") => {}
                Some("text") => {
                    let part = block
                        .get("text")
                        .and_then(Value::as_str)
                        .ok_or("invalid Pi final text block")?;
                    let separator = usize::from(count != 0);
                    if part
                        .len()
                        .checked_add(separator)
                        .is_none_or(|n| n > MAX_OUTCOME_BYTES.saturating_sub(text.len()))
                    {
                        return Err("Pi outcome envelope exceeds bound".into());
                    }
                    if count != 0 {
                        text.push('\n');
                    }
                    text.push_str(part);
                    count += 1;
                }
                _ => return Err("Pi final result contains non-final/unsupported content".into()),
            }
        }
        if count == 0 {
            return Err("Pi final result contains no outcome envelope".into());
        }
        // Duplicate keys (including escaped aliases), trailing values, unknown
        // fields, markdown/prose and partial JSON all fail. Raw native parser
        // diagnostics are deliberately discarded, not echoed to normal logs.
        let envelope: Envelope =
            run_store::decode(text.as_bytes()).map_err(|_| "invalid strict Pi outcome envelope")?;
        if envelope.version != 1
            || envelope.run != request.key.run
            || envelope.operation != request.key.operation
            || envelope.visit != request.visit
        {
            return Err("Pi outcome envelope belongs to another version/operation/visit".into());
        }
        if !outcomes.contains(&envelope.outcome) {
            return Err("Pi outcome is not declared by the frozen workflow".into());
        }
        Ok(Self {
            input: identity,
            assistant,
            completion: Completion::Agent {
                outcome: envelope.outcome,
            },
        })
    }
    /// Only the SAME final message, still terminal after agent_settled, plus a
    /// matching positive scope observation can become a durable receipt proof.
    pub fn settle(
        &self,
        record: &OperationRecord,
        latest: &TurnSnapshot,
        scope: ScopeObservation,
    ) -> Result<(Completion, CompletionProof)> {
        let (completion, terminal) = self.terminal(record, latest)?;
        let proof = CompletionProof { scope, terminal };
        proof.verify(record, &completion)?;
        Ok((completion, proof))
    }
    /// Native terminal facts only: the scope coordinator must still obtain and
    /// persist matching managed-work proof before a receipt can advance anything.
    pub(crate) fn terminal(
        &self,
        record: &OperationRecord,
        latest: &TurnSnapshot,
    ) -> Result<(Completion, NativeTerminal)> {
        if input(record, latest)? != self.input
            || !latest
                .candidate()
                .is_some_and(|message| Arc::ptr_eq(&message, &self.assistant))
        {
            return Err("Pi outcome superseded or native operation not settled".into());
        }
        Ok((
            self.completion.clone(),
            NativeTerminal::AgentSettled {
                request_reference: self.input.reference.clone(),
                aborted: false,
            },
        ))
    }
}
