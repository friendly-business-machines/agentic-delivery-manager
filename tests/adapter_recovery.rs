use agentic_delivery_manager::{
    adapters::{contracts::*, recovery::*},
    model::SessionPolicy,
    runner::{ports::*, records::*},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;
fn input() -> (DispatchRequest, LaunchBinding) {
    let request = DispatchRequest {
        key: OperationKey {
            run: RunId::new("run").unwrap(),
            operation: OperationId::new("op").unwrap(),
        },
        visit: VisitId::new("visit").unwrap(),
        epoch: 1,
        node: "agent".into(),
        context: VisitContext {
            proposal: ProposalId::new("p").unwrap(),
            task: None,
        },
        lineage: vec![],
        kind: RequestKind::Agent {
            agent: "a".into(),
            harness: "pi".into(),
            instructions: "Instructions".into(),
            outcomes: vec!["done".into()],
            skills: Default::default(),
            policy: SessionPolicy::Fresh,
            session: SessionId::new("session").unwrap(),
        },
    };
    let launch = LaunchBinding {
        version: 1,
        project: "project".into(),
        environment: "environment".into(),
        factory_fingerprint: Sha256Digest::bytes(b"factory"),
        directory: DirectoryBinding {
            path: std::env::temp_dir(),
            identity: "dir".into(),
        },
        adapter: "pi".into(),
        profile: "fixture".into(),
        executable: ExecutableBinding {
            path: std::env::temp_dir().join("missing-pi"),
            content: Sha256Digest::bytes(b"fixture"),
            version: "fixture".into(),
        },
        model: Some(ModelBinding {
            provider: "provider".into(),
            model: "model".into(),
        }),
        tools: Default::default(),
        authority: "authority".into(),
        scope_profile: "scope".into(),
        credential_reference: None,
        environment_reference: "env".into(),
    };
    (request, launch)
}
fn policy() -> ConnectionPolicy {
    ConnectionPolicy {
        backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(2),
        total_deadline: Duration::from_secs(1),
        ..ConnectionPolicy::default()
    }
}
#[tokio::test]
async fn transient_pre_admission_attempts_are_bounded_and_preserve_the_exact_binding() {
    let (request, launch) = input();
    let (_hold, stop) = watch::channel(false);
    let seen = Arc::new(Mutex::new(vec![]));
    let copy = seen.clone();
    let error = connect_agent::<(), _, _>(&request, &launch, policy(), stop, move |attempt| {
        copy.lock().unwrap().push(attempt);
        async {
            Err(ConnectError {
                disposition: ConnectDisposition::PreAdmissionTransient,
                reason: "temporary connection failure",
            })
        }
    })
    .await
    .unwrap_err();
    assert_eq!(error.disposition, ConnectDisposition::PreAdmissionTransient);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    for (index, attempt) in seen.iter().enumerate() {
        assert_eq!(attempt.ordinal, index as u32);
        assert_eq!(
            attempt.binding,
            OperationBinding::bind(&request, &launch).unwrap()
        );
    }
}
#[tokio::test]
async fn ambiguous_or_permanent_failure_and_command_requests_are_never_retried() {
    for disposition in [
        ConnectDisposition::Uncertain,
        ConnectDisposition::PreAdmissionPermanent,
    ] {
        let (request, launch) = input();
        let (_hold, stop) = watch::channel(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let copy = calls.clone();
        let error = connect_agent::<(), _, _>(&request, &launch, policy(), stop, move |_| {
            copy.fetch_add(1, Ordering::SeqCst);
            async move {
                Err(ConnectError {
                    disposition,
                    reason: "do not retry",
                })
            }
        })
        .await
        .unwrap_err();
        assert_eq!(error.disposition, disposition);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
    let (mut request, mut launch) = input();
    request.kind = RequestKind::Command {
        argv: vec!["NEVER_EXECUTED".into()],
    };
    launch.adapter = "command".into();
    let (_hold, stop) = watch::channel(false);
    let result = connect_agent::<(), _, _>(&request, &launch, policy(), stop, |_| async {
        panic!("a command must not enter a connection retry factory")
    })
    .await;
    assert_eq!(
        result.unwrap_err().disposition,
        ConnectDisposition::PreAdmissionPermanent
    );
}
#[tokio::test]
async fn stop_preempts_connection_backoff_without_resetting_or_resubmitting_work() {
    let (request, launch) = input();
    let (cancel, stop) = watch::channel(false);
    let calls = Arc::new(AtomicUsize::new(0));
    let copy = calls.clone();
    let task = tokio::spawn(async move {
        connect_agent::<(), _, _>(
            &request,
            &launch,
            ConnectionPolicy {
                backoff: Duration::from_secs(1),
                max_backoff: Duration::from_secs(1),
                total_deadline: Duration::from_secs(5),
                ..policy()
            },
            stop,
            move |_| {
                copy.fetch_add(1, Ordering::SeqCst);
                async {
                    Err(ConnectError {
                        disposition: ConnectDisposition::PreAdmissionTransient,
                        reason: "temporary",
                    })
                }
            },
        )
        .await
    });
    while calls.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    cancel.send_replace(true);
    let error = tokio::time::timeout(Duration::from_millis(200), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.disposition, ConnectDisposition::PreAdmissionPermanent);
    assert!(error.reason.contains("backoff"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn interruption_or_deadline_during_an_attempt_is_uncertain_not_a_retry_permission() {
    for cancel_in_flight in [true, false] {
        let (request, launch) = input();
        let (cancel, stop) = watch::channel(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let copy = calls.clone();
        let task = tokio::spawn(async move {
            connect_agent::<(), _, _>(
                &request,
                &launch,
                ConnectionPolicy {
                    total_deadline: Duration::from_millis(30),
                    ..policy()
                },
                stop,
                move |_| {
                    copy.fetch_add(1, Ordering::SeqCst);
                    std::future::pending()
                },
            )
            .await
        });
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        if cancel_in_flight {
            cancel.send_replace(true);
        }
        let error = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.disposition, ConnectDisposition::Uncertain);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
#[tokio::test]
async fn invalid_recovery_policy_or_preexisting_stop_admits_no_attempt() {
    let (request, launch) = input();
    let (_hold, stop) = watch::channel(true);
    assert!(
        connect_agent::<(), _, _>(&request, &launch, policy(), stop, |_| async {
            panic!("stop must preempt factory")
        })
        .await
        .is_err()
    );
    let (_hold, stop) = watch::channel(false);
    assert!(
        connect_agent::<(), _, _>(
            &request,
            &launch,
            ConnectionPolicy {
                max_retries: 33,
                ..policy()
            },
            stop,
            |_| async { panic!("invalid bounds must preempt factory") }
        )
        .await
        .is_err()
    );
}
