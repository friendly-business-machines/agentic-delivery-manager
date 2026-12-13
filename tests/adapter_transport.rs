#[path = "support/protocol_fixture.rs"]
mod fixture;
use agentic_delivery_manager::adapters::transport::*;
use fixture::attached;
use serde_json::json;
use std::time::Duration;
fn options() -> TransportOptions {
    TransportOptions {
        request_timeout: Duration::from_secs(2),
        close_grace: Duration::from_secs(2),
        ..TransportOptions::default()
    }
}
async fn stopped(owner: RpcOwner) {
    let report = tokio::time::timeout(Duration::from_secs(3), owner.close())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.exit.unwrap().code, Some(0));
}
#[tokio::test]
async fn replies_correlate_by_identity_not_submission_or_arrival_order() {
    let (peer, _events, owner) = attached(options());
    let (first, second) = tokio::join!(
        peer.request(json!({"type":"hold"})),
        peer.request(json!({"type":"release"}))
    );
    assert_eq!(first.unwrap()["id"], "adm-1");
    assert_eq!(second.unwrap()["id"], "adm-2");
    stopped(owner).await;
}
#[tokio::test]
async fn strict_lf_records_accept_crlf_split_bytes_and_embedded_unicode_separators() {
    let (peer, mut events, owner) = attached(options());
    assert!(
        peer.request(json!({"type":"crlf"})).await.unwrap()["success"]
            .as_bool()
            .unwrap()
    );
    assert!(
        peer.request(json!({"type":"split"})).await.unwrap()["success"]
            .as_bool()
            .unwrap()
    );
    peer.request(json!({"type":"unicode"})).await.unwrap();
    let event = events.next().await.unwrap();
    assert_eq!(event["text"], "a\u{2028}b\u{2029}c");
    stopped(owner).await;
}
#[tokio::test]
async fn stderr_is_continuously_drained_bounded_and_not_parsed_as_protocol() {
    let (peer, _events, owner) = attached(TransportOptions {
        diagnostic_bytes: 64,
        ..options()
    });
    peer.request(json!({"type":"stderr"})).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let tail = peer.diagnostic_tail().into_bytes();
            assert!(tail.len() <= 64);
            if tail.ends_with(b"PRIVATE-DIAGNOSTIC-END") {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!format!("{:?}", peer.diagnostic_tail()).contains("PRIVATE-DIAGNOSTIC-END"));
    stopped(owner).await;
}
#[tokio::test]
async fn malformed_oversized_duplicate_unmatched_and_truncated_streams_never_become_success() {
    for command in [
        "malformed",
        "duplicate",
        "oversized",
        "truncated",
        "eof",
        "unmatched",
    ] {
        let (peer, mut events, owner) = attached(TransportOptions {
            record_bytes: 1024,
            ..options()
        });
        let error = tokio::time::timeout(
            Duration::from_secs(3),
            peer.request(json!({"type":command})),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(error.stage, FailureStage::Uncertain, "{command}");
        assert!(peer.fault().is_some());
        assert!(events.next().await.is_err());
        stopped(owner).await;
    }
}
#[tokio::test]
async fn event_queue_pressure_fails_closed_without_stalling_pipe_drain_or_close() {
    let (peer, _events, owner) = attached(TransportOptions {
        events: 1,
        ..options()
    });
    let error = peer.request(json!({"type":"flood"})).await.unwrap_err();
    assert_eq!(error.stage, FailureStage::Uncertain);
    assert!(error.message.contains("capacity"));
    stopped(owner).await;
}
#[tokio::test]
async fn simultaneous_stdout_stderr_pressure_stays_bounded_and_closes_responsively() {
    let (peer, _events, owner) = attached(TransportOptions {
        events: 1,
        diagnostic_bytes: 128,
        ..options()
    });
    let error = tokio::time::timeout(
        Duration::from_secs(2),
        peer.request(json!({"type":"both_flood"})),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(error.stage, FailureStage::Uncertain);
    assert!(peer.diagnostic_tail().into_bytes().len() <= 128);
    stopped(owner).await;
}
#[tokio::test]
async fn depth_and_encoded_size_bounds_fail_before_any_wire_admission() {
    let (peer, _events, owner) = attached(TransportOptions {
        record_bytes: 512,
        ..options()
    });
    let mut deep = json!("leaf");
    for _ in 0..150 {
        deep = json!([deep]);
    }
    for payload in [
        json!({"type":"echo","deep":deep}),
        json!({"type":"echo","escaped":"\n".repeat(300)}),
    ] {
        assert_eq!(
            peer.request(payload).await.unwrap_err().stage,
            FailureStage::BeforeWrite
        );
        assert_eq!(peer.pending_requests(), 0);
    }
    peer.request(json!({"type":"echo"})).await.unwrap();
    stopped(owner).await;
}

#[tokio::test]
async fn normal_request_saturation_does_not_consume_reserved_control_capacity() {
    let (peer, _events, owner) = attached(TransportOptions {
        requests: 1,
        controls: 1,
        ..options()
    });
    let copy = peer.clone();
    let first = tokio::spawn(async move { copy.request(json!({"type":"hold"})).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while peer.pending_requests() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        peer.request(json!({"type":"hold"}))
            .await
            .unwrap_err()
            .stage,
        FailureStage::BeforeWrite
    );
    assert!(
        peer.control(json!({"type":"echo"})).await.unwrap()["success"]
            .as_bool()
            .unwrap()
    );
    peer.control(json!({"type":"release"})).await.unwrap();
    assert!(first.await.unwrap().is_ok());
    stopped(owner).await;
}
#[tokio::test]
async fn command_rejection_before_write_never_leaves_a_pending_native_request() {
    let (peer, _events, owner) = attached(TransportOptions {
        record_bytes: 128,
        ..options()
    });
    for payload in [
        json!({"id":"spoof","type":"echo"}),
        json!({"type":"echo","payload":"x".repeat(1024)}),
        json!("not-an-object"),
    ] {
        assert_eq!(
            peer.request(payload).await.unwrap_err().stage,
            FailureStage::BeforeWrite
        );
    }
    assert!(
        peer.request(json!({"type":"echo"})).await.unwrap()["success"]
            .as_bool()
            .unwrap()
    );
    stopped(owner).await;
}
#[tokio::test]
async fn pending_deadlines_are_owned_even_after_the_calling_future_is_dropped() {
    let (peer, _events, owner) = attached(TransportOptions {
        request_timeout: Duration::from_millis(30),
        ..options()
    });
    let copy = peer.clone();
    let job = tokio::spawn(async move { copy.request(json!({"type":"no_response"})).await });
    tokio::time::sleep(Duration::from_millis(10)).await;
    job.abort();
    let _ = job.await;
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if peer.fault().is_some() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    stopped(owner).await;
}
