#[path = "support/receipt_fixture.rs"]
#[allow(dead_code)]
mod receipts;
use agentic_delivery_manager::{
    adapters::{
        contracts::*,
        inputs::*,
        ledger::*,
        pi::{events::*, result::*},
        scope::*,
    },
    runner::records::*,
};
use serde_json::{Value, json};
use std::sync::Arc;
struct Test {
    f: receipts::Fixture,
    record: OperationRecord,
    input: NativeInput,
}
impl Test {
    async fn new() -> Self {
        let f = receipts::Fixture::with_acceptance(false).await;
        let native = NativeBinding {
            scope: f.proof.scope.scope.clone(),
            process: Some(ProcessIdentity {
                pid: 100,
                generation: "generation".into(),
            }),
            session: Some("session".into()),
            session_file: Some(f.root.path().join("session.jsonl")),
            request_reference: Some("input".into()),
        };
        f.journal
            .accepted(f.request.key.clone(), f.request.epoch, native.clone())
            .await
            .unwrap();
        let input = NativeInput {
            version: 1,
            reference: "input".into(),
            scope: native.scope,
            payload: Sha256Digest::bytes(b"literal input frame"),
            history_cursor: None,
            observed: false,
            state: InputState::Admitting,
        };
        f.journal
            .admit_input(f.request.key.clone(), f.request.epoch, input.clone())
            .await
            .unwrap();
        f.journal
            .input_observed(
                f.request.key.clone(),
                f.request.epoch,
                input.reference.clone(),
                input.scope.clone(),
            )
            .await
            .unwrap();
        let record = f
            .journal
            .input_status(
                f.request.key.clone(),
                f.request.epoch,
                input.reference.clone(),
                input.scope.clone(),
                InputState::Accepted {
                    disposition: InputAcceptance::Started,
                },
            )
            .await
            .unwrap();
        Self { f, record, input }
    }
    fn envelope(&self) -> Value {
        json!({"version":1,"run":self.f.request.key.run,"operation":self.f.request.key.operation,"visit":self.f.request.visit,"outcome":"done"})
    }
    fn events(&self) -> TurnEvents {
        let mut events = TurnEvents::new(Arc::from("input"), self.f.launch.model.clone().unwrap());
        events.bind(&self.input).unwrap();
        events.accepted(InputAcceptance::Started).unwrap();
        events.observe(json!({"type":"message_end","message":{"role":"user","content":"input","timestamp":1}})).unwrap();
        events
    }
    fn assistant(&self, text: &str) -> Value {
        json!({"type":"message_end","message":{"role":"assistant","provider":"provider","model":"model","content":[{"type":"text","text":text}],"stopReason":"stop","timestamp":2}})
    }
    fn final_events(&self, text: &str) -> TurnEvents {
        let mut events = self.events();
        events.observe(self.assistant(text)).unwrap();
        settle(&mut events);
        events
    }
    async fn close(self) {
        self.f.close().await;
    }
}
fn settle(events: &mut TurnEvents) {
    events
        .observe(json!({"type":"agent_end","willRetry":false}))
        .unwrap();
    events
        .observe(json!({"type":"agent_settled","aborted":false}))
        .unwrap();
}
#[tokio::test]
async fn envelope_can_be_validated_early_but_requires_native_settlement_and_matching_scope_before_receipt()
 {
    let t = Test::new().await;
    let mut events = t.events();
    events
        .observe(t.assistant(&t.envelope().to_string()))
        .unwrap();
    let candidate = OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).unwrap();
    assert!(
        candidate
            .settle(&t.record, &events.snapshot(), t.f.proof.scope.clone())
            .is_err()
    );
    settle(&mut events);
    for state in [
        ScopeState::Active,
        ScopeState::Unknown("uncertain".into()),
        ScopeState::NeverAdmitted,
    ] {
        let scope = ScopeObservation {
            scope: t.input.scope.clone(),
            state,
        };
        assert!(
            candidate
                .settle(&t.record, &events.snapshot(), scope)
                .is_err()
        );
    }
    let mut foreign = t.f.proof.scope.clone();
    foreign.scope.native_generation = "foreign".into();
    assert!(
        candidate
            .settle(&t.record, &events.snapshot(), foreign)
            .is_err()
    );
    let (completion, proof) = candidate
        .settle(&t.record, &events.snapshot(), t.f.proof.scope.clone())
        .unwrap();
    assert_eq!(
        completion,
        Completion::Agent {
            outcome: "done".into()
        }
    );
    t.f.journal
        .complete(
            t.f.request.key.clone(),
            t.f.request.epoch,
            completion,
            proof,
        )
        .await
        .unwrap();
    t.close().await;
}
#[tokio::test]
async fn duplicates_unknown_keys_multiple_partial_fenced_and_prose_results_are_rejected_without_echo()
 {
    let t = Test::new().await;
    let valid = t.envelope().to_string();
    let prefix = valid.strip_suffix('}').unwrap();
    let bad = [
        format!("{prefix},\"outcome\":\"done\"}}"),
        format!("{prefix},\"out\\u0063ome\":\"done\"}}"),
        format!("{prefix},\"PRIVATE-CREDENTIAL\":\"PRIVATE-VALUE\"}}"),
        format!("{valid}\n{valid}"),
        format!("```json\n{valid}\n```"),
        format!("Done! {valid}"),
        prefix.to_owned(),
        "null".into(),
        "[]".into(),
        "true".into(),
    ];
    for text in bad {
        let events = t.final_events(&text);
        let error =
            OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).unwrap_err();
        assert!(!error.contains("PRIVATE-CREDENTIAL"));
        assert!(!error.contains("PRIVATE-VALUE"));
    }
    for (key, value) in [
        ("version", json!(2)),
        ("version", json!(1.0)),
        ("version", json!(true)),
        ("run", json!("other-run")),
        ("operation", json!("other-operation")),
        ("visit", json!("other-visit")),
        ("outcome", json!("invented-node")),
        ("outcome", json!("DONE")),
    ] {
        let mut body = t.envelope();
        body[key] = value;
        assert!(
            OutcomeCandidate::parse(
                &t.f.request,
                &t.record,
                &t.final_events(&body.to_string()).snapshot()
            )
            .is_err(),
            "{key}"
        );
    }
    let snapshot = t.f.journal.snapshot().await.unwrap();
    assert!(matches!(
        snapshot.operations[&t.f.request.key.operation].stage,
        OperationStage::Running
    ));
    t.close().await;
}
#[tokio::test]
async fn absent_cached_streamed_generic_success_and_unsuccessful_native_messages_never_route() {
    let t = Test::new().await;
    let text = t.envelope().to_string();
    let mut events = t.events();
    events.observe(json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":text}})).unwrap();
    settle(&mut events);
    assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).is_err());
    let mut cached = t.events();
    cached.observe(t.assistant(&text)).unwrap();
    settle(&mut cached);
    let mut snapshot = cached.snapshot();
    snapshot.observed_input = false;
    assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &snapshot).is_err());
    snapshot = cached.snapshot();
    snapshot.input.as_mut().unwrap().reference = "prior-input".into();
    assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &snapshot).is_err());
    for reason in [
        "length", "error", "aborted", "toolUse", "deferred", "pending",
    ] {
        let mut snapshot = cached.snapshot();
        let mut message = snapshot.assistant.as_ref().unwrap().as_ref().clone();
        message["stopReason"] = json!(reason);
        snapshot.assistant = Some(Arc::new(message));
        assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &snapshot).is_err());
    }
    let mut snapshot = cached.snapshot();
    snapshot.acceptance = Some(InputAcceptance::Handled);
    assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &snapshot).is_err());
    let mut wrong = t.record.clone();
    wrong.initial_input.as_mut().unwrap().state = InputState::Unknown {
        reason: "lost response".into(),
    };
    assert!(OutcomeCandidate::parse(&t.f.request, &wrong, &cached.snapshot()).is_err());
    t.close().await;
}
#[tokio::test]
async fn bounded_text_blocks_ignore_thinking_but_reject_multiple_objects_tools_and_oversize_content()
 {
    let t = Test::new().await;
    let text = t.envelope().to_string();
    let mut events = t.events();
    let mut message = t.assistant(&text);
    message["message"]["content"] =
        json!([{"type":"thinking","thinking":"not a result"},{"type":"text","text":text}]);
    events.observe(message).unwrap();
    settle(&mut events);
    assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).is_ok());
    for blocks in [
        json!([{"type":"thinking","thinking":text}]),
        json!([{"type":"text","text":text},{"type":"text","text":text}]),
        json!([{"type":"text","text":text},{"type":"toolCall","id":"tool","name":"bash","arguments":{}}]),
        json!([{"type":"text","text":" ".repeat(MAX_OUTCOME_BYTES+1)}]),
    ] {
        let mut snapshot = events.snapshot();
        let mut message = snapshot.assistant.as_ref().unwrap().as_ref().clone();
        message["content"] = blocks;
        snapshot.assistant = Some(Arc::new(message));
        assert!(OutcomeCandidate::parse(&t.f.request, &t.record, &snapshot).is_err());
    }
    t.close().await;
}
#[tokio::test]
async fn later_automatic_work_or_replaced_authoritative_message_invalidates_an_earlier_candidate() {
    let t = Test::new().await;
    let text = t.envelope().to_string();
    let mut events = t.final_events(&text);
    let candidate = OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).unwrap();
    events.observe(json!({"type":"agent_start"})).unwrap();
    assert!(
        candidate
            .settle(&t.record, &events.snapshot(), t.f.proof.scope.clone())
            .is_err()
    );
    events.observe(t.assistant(&text)).unwrap();
    settle(&mut events);
    assert!(
        candidate
            .settle(&t.record, &events.snapshot(), t.f.proof.scope.clone())
            .is_err()
    );
    let new = OutcomeCandidate::parse(&t.f.request, &t.record, &events.snapshot()).unwrap();
    assert!(
        new.settle(&t.record, &events.snapshot(), t.f.proof.scope.clone())
            .is_ok()
    );
    let mut changed = t.f.request.clone();
    changed.context.task = Some(TaskId::new("foreign-task").unwrap());
    assert!(OutcomeCandidate::parse(&changed, &t.record, &events.snapshot()).is_err());
    t.close().await;
}
