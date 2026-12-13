//! Inert embedding example: no stdin loop, TUI, permission UI or adm run command.
use agentic_delivery_manager::{
    adapters::human::{AnswerReceipt, HumanGateway, PendingQuestion},
    runner::{Handle, records::Result},
};
/// The embedding host renders a specific committed snapshot to an operator, then
/// supplies their EXPLICIT selection. EOF/disconnection is None, never approval.
pub async fn submit_operator_selection(
    handle: Handle,
    question: &PendingQuestion,
    selection: Option<String>,
) -> Result<Option<AnswerReceipt>> {
    let gateway = HumanGateway::new(handle);
    let input = selection
        .map(|choice| question.answer(choice))
        .transpose()?;
    gateway.submit(input).await // success only after the existing durable commit
}
// Keep the host's Runner Handle alive independently of its frontend/gateway.
// After a lost acknowledgement, inspect the original question/run/visit; do not
// manufacture success, default a choice or apply the old input to a new question.
fn main() {}
