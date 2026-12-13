#![cfg(unix)]
#[path = "support/protocol_fixture.rs"]
mod fixture;
#[path = "support/receipt_fixture.rs"]
#[allow(dead_code)]
mod receipts;
use agentic_delivery_manager::{
    adapters::{
        contracts::*,
        inputs::*,
        ledger::*,
        pi::{events::*, prompt::*, turn::*},
        transport::*,
    },
    run_store::CommitFault,
    runner::ports::*,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
fn machine() -> TurnEvents {
    TurnEvents::new(
        Arc::from("immutable-message"),
        ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        },
    )
}
fn user() -> Value {
    json!({"type":"message_end","message":{"role":"user","content":[{"type":"text","text":"immutable-message"}],"timestamp":1}})
}
fn assistant(reason: &str, text: &str) -> Value {
    json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":text}],"provider":"provider","model":"model","stopReason":reason,"timestamp":2}})
}
fn finish(machine: &mut TurnEvents) {
    machine
        .observe(json!({"type":"agent_end","messages":[],"willRetry":false}))
        .unwrap();
    machine
        .observe(json!({"type":"agent_settled","aborted":false}))
        .unwrap();
}
#[test]
fn stale_cached_output_deltas_and_acceptance_are_not_authoritative_results() {
    let mut events = machine();
    events.accepted(InputAcceptance::Queued).unwrap();
    events.observe(assistant("stop", "cached reply")).unwrap();
    finish(&mut events);
    assert!(events.snapshot().candidate().is_none());
    assert!(events.observe(user()).unwrap());
    events.observe(json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"{\"outcome\":\"done\"}"}})).unwrap();
    finish(&mut events);
    assert!(events.snapshot().candidate().is_none());
    events
        .observe(assistant("stop", "authoritative reply"))
        .unwrap();
    assert!(events.snapshot().candidate().is_none());
    finish(&mut events);
    let candidate = events.snapshot().candidate().unwrap();
    assert_eq!(candidate["content"][0]["text"], "authoritative reply");
    // A candidate is still neither a parsed workflow outcome nor scope proof.
}
#[test]
fn lower_level_agent_end_does_not_settle_retry_compaction_tools_or_abort() {
    let mut events = machine();
    events.accepted(InputAcceptance::Started).unwrap();
    events.observe(user()).unwrap();
    events.observe(assistant("stop", "first")).unwrap();
    events
        .observe(json!({"type":"agent_end","willRetry":true}))
        .unwrap();
    assert!(events.snapshot().candidate().is_none());
    events.observe(json!({"type":"auto_retry_start"})).unwrap();
    assert!(
        events
            .observe(json!({"type":"agent_settled","aborted":false}))
            .is_err()
    );
    events.observe(json!({"type":"auto_retry_end"})).unwrap();
    events.observe(json!({"type":"agent_start"})).unwrap();
    events.observe(assistant("stop", "retried")).unwrap();
    finish(&mut events);
    assert!(events.snapshot().candidate().is_some());
    events
        .observe(json!({"type":"auto_compaction_start"}))
        .unwrap();
    assert!(events.snapshot().candidate().is_none());
    assert!(
        events
            .observe(json!({"type":"agent_settled","aborted":false}))
            .is_err()
    );
    events
        .observe(json!({"type":"auto_compaction_end"}))
        .unwrap();
    finish(&mut events);
    assert!(events.snapshot().candidate().is_some());
    events
        .observe(json!({"type":"tool_execution_start","toolCallId":"tool-1"}))
        .unwrap();
    assert!(events.snapshot().candidate().is_none());
    assert!(
        events
            .observe(json!({"type":"agent_settled","aborted":false}))
            .is_err()
    );
    events
        .observe(json!({"type":"tool_execution_end","toolCallId":"tool-1"}))
        .unwrap();
    events.observe(assistant("stop", "after tool")).unwrap();
    finish(&mut events);
    events
        .observe(json!({"type":"agent_settled","aborted":true}))
        .unwrap();
    assert!(events.snapshot().candidate().is_none());
}
#[test]
fn truncated_error_deferred_tool_use_handled_and_foreign_events_never_supply_a_candidate() {
    for reason in ["length", "error", "aborted", "deferred", "toolUse"] {
        let mut events = machine();
        events.accepted(InputAcceptance::Started).unwrap();
        events.observe(user()).unwrap();
        events.observe(assistant(reason, "looks done")).unwrap();
        finish(&mut events);
        assert!(events.snapshot().candidate().is_none(), "{reason}");
    }
    let mut handled = machine();
    handled.accepted(InputAcceptance::Handled).unwrap();
    assert!(handled.observe(user()).is_err());
    assert!(handled.snapshot().candidate().is_none());
    let mut events = machine();
    events.observe(user()).unwrap();
    assert!(events.observe(user()).is_err());
    assert!(
        events
            .observe(json!({"type":"message_end","message":{"role":"user","content":"foreign"}}))
            .is_err()
    );
    assert!(
        events
            .observe(json!({"type":"extension_ui_request","method":"confirm"}))
            .is_err()
    );
    for i in 0..128 {
        events
            .observe(json!({"type":"tool_execution_start","toolCallId":format!("tool-{i}")}))
            .unwrap();
    }
    assert!(
        events
            .observe(json!({"type":"tool_execution_start","toolCallId":"tool-overflow"}))
            .is_err()
    );
}
#[test]
fn prompt_dispositions_are_strictly_correlated_without_native_error_disclosure() {
    for (word, expected) in [
        ("started", InputAcceptance::Started),
        ("queued", InputAcceptance::Queued),
        ("handled", InputAcceptance::Handled),
    ] {
        assert_eq!(parse_prompt_reply(json!({"type":"response","id":"ref","command":"prompt","success":true,"data":{"disposition":word}}),"ref").unwrap(),PromptReply::Accepted(expected));
    }
    assert_eq!(parse_prompt_reply(json!({"type":"response","id":"ref","command":"prompt","success":false,"error":"PRIVATE-ERROR"}),"ref").unwrap(),PromptReply::Rejected);
    for value in [
        json!({"type":"response","id":"wrong","command":"prompt","success":true,"data":{"disposition":"started"}}),
        json!({"type":"response","id":"ref","command":"prompt","success":true}),
        json!({"type":"response","id":"ref","command":"prompt","success":true,"error":"PRIVATE-ERROR","data":{"disposition":"started"}}),
        json!({"type":"response","id":"ref","command":"prompt","success":true,"data":{"disposition":"completed"}}),
    ] {
        let error = parse_prompt_reply(value, "ref").unwrap_err();
        assert!(!error.contains("PRIVATE-ERROR"));
    }
}
async fn config(f: &receipts::Fixture, gate: InputGate) -> TurnConfig {
    let record = f
        .journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    let scope = f.proof.scope.scope.clone();
    TurnConfig {
        request: f.request.clone(),
        record,
        journal: f.journal.clone(),
        native: NativeBinding {
            scope,
            process: None,
            session: Some("session".into()),
            session_file: Some(f.root.path().join("session.jsonl")),
            request_reference: None,
        },
        history_cursor: None,
        prompt_bytes: 1024 * 1024,
        admission: gate,
    }
}
async fn until(
    client: &mut PiTurnClient,
    predicate: impl Fn(&TurnSnapshot) -> bool,
) -> TurnSnapshot {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let snapshot = client.snapshot();
            if predicate(&snapshot) {
                return snapshot;
            }
            client.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn frozen_prompt_is_literal_bounded_and_preserves_absent_proposal_task_without_guessing() {
    let f = receipts::Fixture::with_acceptance(false).await;
    let prompt = PromptMessage::render(&f.request, 1024 * 1024).unwrap();
    let RequestKind::Agent { instructions, .. } = &f.request.kind else {
        unreachable!()
    };
    assert!(prompt.text().contains(instructions));
    assert!(prompt.text().contains("\"task\":null"));
    assert!(prompt.text().contains("\"proposal\":\"proposal\""));
    assert!(prompt.text().contains("\"allowed_outcomes\":[\"done\"]"));
    assert!(!format!("{prompt:?}").contains(instructions));
    assert!(PromptMessage::render(&f.request, 32).is_err());
    let mut task = f.request.clone();
    task.context.task =
        Some(agentic_delivery_manager::runner::records::TaskId::new("explicit-task").unwrap());
    assert!(
        PromptMessage::render(&task, 1024 * 1024)
            .unwrap()
            .text()
            .contains("explicit-task")
    );
    f.close().await;
}
#[tokio::test]
async fn early_native_events_survive_delayed_acceptance_and_cancelled_clients_without_replay() {
    for mode in ["turn-fast", "turn-queued"] {
        let f = receipts::Fixture::with_acceptance(false).await;
        let (peer, events, transport_owner) = fixture::attached_scope(
            TransportOptions::default(),
            mode,
            Some(f.proof.scope.scope.clone()),
        );
        let cfg = config(&f, InputGate::new()).await;
        let (mut client, owner) = start(cfg, peer.clone(), events).await.unwrap();
        let mut cancelled = client.clone();
        let waiter = tokio::spawn(async move {
            let _ = cancelled.changed().await;
        });
        waiter.abort();
        let early = until(&mut client, |s| {
            s.observed_input && s.settled == Some(false)
        })
        .await;
        assert_eq!(early.acceptance, None);
        assert!(early.candidate().is_none());
        let snapshot = f.journal.snapshot().await.unwrap();
        let input = snapshot.operations[&f.request.key.operation]
            .initial_input
            .as_ref()
            .unwrap();
        assert!(input.observed);
        assert_eq!(input.state, InputState::Admitting);
        peer.control(json!({"type":"release_acceptance"}))
            .await
            .unwrap();
        let completed = until(&mut client, |s| s.candidate().is_some()).await;
        assert_eq!(
            completed.candidate().unwrap()["content"][0]["text"],
            "authoritative final"
        );
        assert_eq!(
            completed.acceptance,
            Some(if mode == "turn-queued" {
                InputAcceptance::Queued
            } else {
                InputAcceptance::Started
            })
        );
        assert_eq!(
            peer.request(json!({"type":"prompt_count"})).await.unwrap()["data"]["count"],
            1
        );
        let snapshot = f.journal.snapshot().await.unwrap();
        assert!(matches!(
            snapshot.operations[&f.request.key.operation]
                .initial_input
                .as_ref()
                .unwrap()
                .state,
            InputState::Accepted { .. }
        ));
        assert!(matches!(
            snapshot.operations[&f.request.key.operation].stage,
            OperationStage::Running
        ));
        owner.close().await;
        assert_eq!(
            transport_owner.close().await.unwrap().exit.unwrap().code,
            Some(0)
        );
        drop(client);
        f.close().await;
    }
}
#[tokio::test]
async fn agent_end_alone_and_handled_or_rejected_inputs_leave_business_work_unresolved() {
    let f = receipts::Fixture::with_acceptance(false).await;
    let (peer, events, transport_owner) = fixture::attached_scope(
        TransportOptions::default(),
        "turn-unsettled",
        Some(f.proof.scope.scope.clone()),
    );
    let (mut client, owner) = start(config(&f, InputGate::new()).await, peer.clone(), events)
        .await
        .unwrap();
    until(&mut client, |s| s.agent_ended).await;
    peer.control(json!({"type":"release_acceptance"}))
        .await
        .unwrap();
    let state = until(&mut client, |s| s.acceptance.is_some()).await;
    assert!(state.candidate().is_none());
    peer.control(json!({"type":"release_settle"}))
        .await
        .unwrap();
    until(&mut client, |s| s.candidate().is_some()).await;
    owner.close().await;
    transport_owner.close().await.unwrap();
    drop(client);
    f.close().await;
    for mode in ["turn-handled", "turn-rejected"] {
        let f = receipts::Fixture::with_acceptance(false).await;
        let (peer, events, transport_owner) = fixture::attached_scope(
            TransportOptions::default(),
            mode,
            Some(f.proof.scope.scope.clone()),
        );
        let (mut client, owner) = start(config(&f, InputGate::new()).await, peer, events)
            .await
            .unwrap();
        let status = until(&mut client, |s| s.problem.is_some()).await;
        assert!(status.candidate().is_none());
        assert!(!format!("{status:?}").contains("PRIVATE-NATIVE-ERROR"));
        owner.close().await;
        transport_owner.close().await.unwrap();
        drop(client);
        f.close().await;
    }
}
#[tokio::test]
async fn uncertain_native_acceptance_is_durable_and_never_authorizes_another_initial_prompt() {
    let f = receipts::Fixture::with_acceptance(false).await;
    let options = TransportOptions {
        request_timeout: Duration::from_millis(500),
        ..TransportOptions::default()
    };
    let (peer, events, transport_owner) =
        fixture::attached_scope(options, "turn-lost", Some(f.proof.scope.scope.clone()));
    let (mut client, owner) = start(config(&f, InputGate::new()).await, peer.clone(), events)
        .await
        .unwrap();
    until(&mut client, |s| s.problem.is_some()).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = f.journal.snapshot().await.unwrap();
            if matches!(
                snapshot.operations[&f.request.key.operation]
                    .initial_input
                    .as_ref()
                    .map(|i| &i.state),
                Some(InputState::Unknown { .. })
            ) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let cfg = config(&f, InputGate::new()).await;
    assert!(cfg.record.initial_input.is_some());
    let (_peer, empty_events, other) = fixture::attached(TransportOptions::default());
    assert!(start(cfg, peer, empty_events).await.is_err());
    other.close().await.unwrap();
    owner.close().await;
    transport_owner.close().await.unwrap();
    drop(client);
    f.close().await;
}
#[tokio::test]
async fn input_registration_failure_including_lost_ack_never_writes_the_reserved_prompt() {
    for fault in [
        CommitFault::Before,
        CommitFault::During,
        CommitFault::AfterCommit,
    ] {
        let f = receipts::Fixture::with_acceptance(false).await;
        f.journal
            .failure_injector()
            .next_transition("input_admission", fault);
        let (peer, events, transport_owner) = fixture::attached_scope(
            TransportOptions::default(),
            "profile-good",
            Some(f.proof.scope.scope.clone()),
        );
        let (mut client, owner) = start(config(&f, InputGate::new()).await, peer.clone(), events)
            .await
            .unwrap();
        until(&mut client, |s| s.problem.is_some()).await;
        assert_eq!(
            peer.request(json!({"type":"prompt_count"})).await.unwrap()["data"]["count"],
            0
        );
        let snapshot = f.journal.snapshot().await.unwrap();
        if matches!(fault, CommitFault::AfterCommit) {
            assert_eq!(
                snapshot.operations[&f.request.key.operation]
                    .initial_input
                    .as_ref()
                    .unwrap()
                    .state,
                InputState::NeverWritten
            );
        } else {
            assert!(
                snapshot.operations[&f.request.key.operation]
                    .initial_input
                    .is_none()
            );
        }
        owner.close().await;
        assert_eq!(
            transport_owner.close().await.unwrap().exit.unwrap().code,
            Some(0)
        );
        drop(client);
        f.close().await;
    }
}
#[tokio::test]
async fn reserved_frames_are_single_use_bounded_and_fenced_even_if_stop_controls_overtake_them() {
    let (peer, _events, owner) = fixture::attached_mode(
        TransportOptions {
            requests: 1,
            request_timeout: Duration::from_millis(100),
            ..TransportOptions::default()
        },
        "profile-good",
    );
    let frame = peer
        .reserve(json!({"type":"prompt","message":"NEVER PROMPT"}))
        .unwrap();
    let reference = frame.id().to_owned();
    assert_eq!(frame.digest(), frame.digest());
    assert!(!format!("{frame:?}").contains("NEVER PROMPT"));
    assert!(peer.reserve(json!({"type":"another"})).is_err());
    assert_eq!(peer.pending_requests(), 0);
    let gate = InputGate::new();
    let old = gate.clone();
    gate.close();
    assert!(old.is_closed());
    assert!(!InputGate::new().is_closed());
    peer.control(json!({"type":"abort"})).await.unwrap();
    assert_eq!(
        frame.send_guarded(gate).await.unwrap_err().stage,
        FailureStage::BeforeWrite
    );
    assert!(peer.fault().is_none());
    let expired = peer
        .reserve(json!({"type":"prompt","message":"EXPIRED"}))
        .unwrap();
    assert_ne!(reference, expired.id());
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        expired.send().await.unwrap_err().stage,
        FailureStage::BeforeWrite
    );
    assert_eq!(owner.close().await.unwrap().exit.unwrap().code, Some(0));
}
#[tokio::test(flavor = "current_thread")]
async fn a_stop_control_overtakes_an_actually_queued_prompt_without_leaving_future_admission() {
    use std::{
        future::{Future, poll_fn},
        task::Poll,
    };
    let (peer, _events, owner) = fixture::attached_mode(
        TransportOptions {
            requests: 1,
            ..TransportOptions::default()
        },
        "profile-good",
    );
    let gate = InputGate::new();
    let frame = peer
        .reserve(json!({"type":"prompt","message":"MUST NEVER REACH NATIVE"}))
        .unwrap();
    let mut prompt = Box::pin(frame.send_guarded(gate.clone()));
    poll_fn(|cx| {
        assert!(prompt.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(peer.pending_requests(), 1);
    gate.close();
    let mut stop = Box::pin(peer.control(json!({"type":"abort"})));
    poll_fn(|cx| {
        assert!(stop.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    // Neither poll yielded to the current-thread writer. Its reserved control
    // lane wins, and the old normal frame must then be rejected, not run late.
    let (result, stopped) = tokio::join!(prompt, stop);
    assert_eq!(result.unwrap_err().stage, FailureStage::BeforeWrite);
    assert!(stopped.unwrap()["success"].as_bool().unwrap());
    assert!(peer.fault().is_none());
    assert_eq!(owner.close().await.unwrap().exit.unwrap().code, Some(0));
}
#[tokio::test]
async fn a_foreign_event_subscription_cannot_attest_the_original_scoped_prompt() {
    let f = receipts::Fixture::with_acceptance(false).await;
    let (peer, events, transport_owner) = fixture::attached_scope(
        TransportOptions::default(),
        "profile-good",
        Some(f.proof.scope.scope.clone()),
    );
    let (_other, foreign_events, other_owner) = fixture::attached(TransportOptions::default());
    assert_ne!(events.scope(), foreign_events.scope());
    let cfg = config(&f, InputGate::new()).await;
    assert!(start(cfg, peer.clone(), foreign_events).await.is_err());
    assert_eq!(
        peer.control(json!({"type":"prompt_count"})).await.unwrap()["data"]["count"],
        0
    );
    other_owner.close().await.unwrap();
    transport_owner.close().await.unwrap();
    drop(events);
    f.close().await;
}
#[tokio::test]
async fn changed_frozen_context_or_closed_old_input_gate_refuses_before_native_prompting() {
    for mutate in [true, false] {
        let f = receipts::Fixture::with_acceptance(false).await;
        let (peer, events, transport_owner) = fixture::attached_scope(
            TransportOptions::default(),
            "profile-good",
            Some(f.proof.scope.scope.clone()),
        );
        let gate = InputGate::new();
        let mut cfg = config(&f, gate.clone()).await;
        if mutate {
            cfg.request.context.task = Some(
                agentic_delivery_manager::runner::records::TaskId::new("foreign-task").unwrap(),
            );
        } else {
            gate.close();
        }
        assert!(start(cfg, peer.clone(), events).await.is_err());
        assert_eq!(
            peer.request(json!({"type":"prompt_count"})).await.unwrap()["data"]["count"],
            0
        );
        assert_eq!(
            transport_owner.close().await.unwrap().exit.unwrap().code,
            Some(0)
        );
        f.close().await;
    }
}
#[tokio::test]
async fn learned_native_facts_can_only_be_enriched_not_changed_and_input_identity_is_immutable() {
    let f = receipts::Fixture::with_acceptance(false).await;
    let mut native = NativeBinding {
        scope: f.proof.scope.scope.clone(),
        process: Some(ProcessIdentity {
            pid: 100,
            generation: "generation".into(),
        }),
        session: None,
        session_file: None,
        request_reference: None,
    };
    f.journal
        .accepted(f.request.key.clone(), f.request.epoch, native.clone())
        .await
        .unwrap();
    native.session = Some("session".into());
    native.session_file = Some(f.root.path().join("session.jsonl"));
    native.request_reference = Some("reference".into());
    f.journal
        .accepted(f.request.key.clone(), f.request.epoch, native.clone())
        .await
        .unwrap();
    let mut changed = native.clone();
    changed.process.as_mut().unwrap().generation = "replacement".into();
    assert!(
        f.journal
            .accepted(f.request.key.clone(), f.request.epoch, changed)
            .await
            .is_err()
    );
    let input = NativeInput {
        version: 1,
        reference: "reference".into(),
        scope: native.scope.clone(),
        payload: Sha256Digest::bytes(b"frame"),
        history_cursor: Some("cursor".into()),
        observed: false,
        state: InputState::Admitting,
    };
    f.journal
        .admit_input(f.request.key.clone(), f.request.epoch, input.clone())
        .await
        .unwrap();
    assert!(
        f.journal
            .admit_input(f.request.key.clone(), f.request.epoch, input)
            .await
            .is_err()
    );
    assert!(
        f.journal
            .input_status(
                f.request.key.clone(),
                f.request.epoch,
                "foreign".into(),
                native.scope.clone(),
                InputState::NeverWritten
            )
            .await
            .is_err()
    );
    f.journal
        .input_observed(
            f.request.key.clone(),
            f.request.epoch,
            "reference".into(),
            native.scope.clone(),
        )
        .await
        .unwrap();
    assert!(
        f.journal
            .input_status(
                f.request.key.clone(),
                f.request.epoch,
                "reference".into(),
                native.scope.clone(),
                InputState::NeverWritten
            )
            .await
            .is_err()
    );
    f.journal
        .input_status(
            f.request.key.clone(),
            f.request.epoch,
            "reference".into(),
            native.scope,
            InputState::Accepted {
                disposition: InputAcceptance::Started,
            },
        )
        .await
        .unwrap();
    f.close().await;
}
