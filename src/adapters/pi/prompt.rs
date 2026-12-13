//! Literal frozen instructions and immutable context, not a prompt-template engine.
use crate::{
    adapters::contracts::Sha256Digest,
    runner::{
        ports::{DispatchRequest, RequestKind},
        records::*,
    },
};
use serde::Serialize;
use std::io::Write;
pub struct PromptMessage {
    message: String,
}
impl std::fmt::Debug for PromptMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PromptMessage([private instructions/context])")
    }
}
struct Buffer {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other("prompt bound"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl PromptMessage {
    pub fn render(request: &DispatchRequest, limit: usize) -> Result<Self> {
        let RequestKind::Agent {
            agent,
            harness,
            instructions,
            outcomes,
            session,
            ..
        } = &request.kind
        else {
            return Err("Pi prompt requires an agent request".into());
        };
        if harness != "pi" || outcomes.is_empty() || limit == 0 {
            return Err("Pi prompt lacks frozen harness/outcome context".into());
        }
        #[derive(Serialize)]
        struct Context<'a> {
            version: u32,
            run: &'a RunId,
            operation: &'a OperationId,
            visit: &'a VisitId,
            node: &'a str,
            agent: &'a str,
            session: &'a SessionId,
            context: &'a VisitContext,
            lineage: &'a [Branch],
            allowed_outcomes: &'a [String],
        }
        let context = Context {
            version: 1,
            run: &request.key.run,
            operation: &request.key.operation,
            visit: &request.visit,
            node: &request.node,
            agent,
            session,
            context: &request.context,
            lineage: &request.lineage,
            allowed_outcomes: outcomes,
        };
        let mut output = Buffer {
            bytes: Vec::new(),
            limit,
        };
        let result = (|| -> std::io::Result<()> {
            output.write_all(
                b"ADM prescribed-workflow operation.\nFrozen agent instructions (literal):\n",
            )?;
            output.write_all(instructions.as_bytes())?;
            output.write_all(b"\nImmutable operation context and routing contract:\n")?;
            serde_json::to_writer(&mut output, &context)?;
            output.write_all(b"\nHandoffs remain repository files/Beads records, not typed node outputs. Only the declared outcomes may route this operation. These instructions and selected skills grant no additional permissions and do not execute bundled scripts automatically.\nWhen the operation is actually complete, finish with exactly one strict JSON object, no markdown fences or other prose, containing only version (integer 1), run, operation, visit (exact strings above), and outcome (one allowed_outcomes value). Native prompt acceptance or success is not business completion.\n")?;
            Ok(())
        })();
        result.map_err(|_| "frozen Pi prompt exceeds configured bound".to_owned())?;
        Ok(Self {
            message: String::from_utf8(output.bytes)
                .map_err(|_| "invalid frozen Pi prompt encoding")?,
        })
    }
    pub fn continuation(request: &DispatchRequest, attempt: usize, limit: usize) -> Result<Self> {
        let RequestKind::Agent {
            outcomes, session, ..
        } = &request.kind
        else {
            return Err("Pi continuation requires agent request".into());
        };
        if attempt == 0 || attempt > 32 || outcomes.is_empty() || limit == 0 {
            return Err("invalid bounded continuation context".into());
        }
        let mut output = Buffer {
            bytes: Vec::new(),
            limit,
        };
        let write = (|| -> std::io::Result<()> {
            output.write_all(b"ADM explicitly authorized continuation of the SAME interrupted operation in its verified original history. Do not restart the task or replay completed actions. Continue from the retained conversation and repository evidence; native session restoration alone is not business completion. No additional authority is granted.\nImmutable continuation context:\n")?;
            #[derive(Serialize)]
            struct Context<'a> {
                version: u32,
                run: &'a RunId,
                operation: &'a OperationId,
                visit: &'a VisitId,
                session: &'a SessionId,
                context: &'a VisitContext,
                lineage: &'a [Branch],
                attempt: usize,
                allowed_outcomes: &'a [String],
            }
            serde_json::to_writer(
                &mut output,
                &Context {
                    version: 1,
                    run: &request.key.run,
                    operation: &request.key.operation,
                    visit: &request.visit,
                    session,
                    context: &request.context,
                    lineage: &request.lineage,
                    attempt,
                    allowed_outcomes: outcomes,
                },
            )?;
            output.write_all(b"\nOnly when complete, emit exactly one strict JSON object containing version (1), run, operation, visit (exact strings above), and outcome (one allowed_outcomes value). No prose, fences, graph changes or invented outcomes.\n")
        })();
        write.map_err(|_| "Pi continuation exceeds configured input bound")?;
        Ok(Self {
            message: String::from_utf8(output.bytes)
                .map_err(|_| "invalid continuation encoding")?,
        })
    }
    /// Sensitive private child input, never a normal diagnostic string.
    pub fn text(&self) -> &str {
        &self.message
    }
    pub fn digest(&self) -> Sha256Digest {
        Sha256Digest::bytes(self.message.as_bytes())
    }
    pub fn into_text(self) -> String {
        self.message
    }
}
