use agentic_delivery_manager::{
    decisions::{CommandResult, SignalNumber, command_outcome},
    model::{Context, Node, SessionPolicy},
    runner::records::Completion,
};
fn command() -> Node {
    Node::Command {
        id: "command".into(),
        argv: vec!["program".into()],
        context: Context::Proposal,
    }
}
#[test]
fn actual_signal_is_not_a_numeric_exit_or_launch_failure() {
    let signal = SignalNumber::new(15).unwrap();
    assert_eq!(
        command_outcome(CommandResult::Signaled(signal)),
        "exited_nonzero"
    );
    let completion = Completion::CommandSignaled {
        signal,
        core_dumped: false,
    };
    assert_eq!(completion.outcome(&command()).unwrap(), "exited_nonzero");
    let json = serde_json::to_string(&completion).unwrap();
    assert_eq!(
        json,
        r#"{"kind":"command_signaled","signal":15,"core_dumped":false}"#
    );
    assert!(!json.contains("exit"));
    assert_eq!(
        serde_json::from_str::<Completion>(&json).unwrap(),
        completion
    );
    let unrelated = Node::Agent {
        id: "agent".into(),
        agent: "a".into(),
        outcomes: vec!["exited_nonzero".into()],
        context: Context::Proposal,
        session: SessionPolicy::Fresh,
    };
    assert!(completion.outcome(&unrelated).is_err());
}
#[test]
fn legacy_command_representations_preserve_their_meaning() {
    for (json, outcome, completion) in [
        (
            r#"{"kind":"command","exit":0}"#,
            "exited_zero",
            Completion::Command { exit: Some(0) },
        ),
        (
            r#"{"kind":"command","exit":-1}"#,
            "exited_nonzero",
            Completion::Command { exit: Some(-1) },
        ),
        (
            r#"{"kind":"command","exit":null}"#,
            "launch_error",
            Completion::Command { exit: None },
        ),
    ] {
        let decoded: Completion = serde_json::from_str(json).unwrap();
        assert_eq!(decoded, completion);
        assert_eq!(decoded.outcome(&command()).unwrap(), outcome);
        assert_eq!(serde_json::to_string(&decoded).unwrap(), json);
    }
}
#[test]
fn invalid_signal_or_ambiguous_termination_is_rejected() {
    for json in [
        r#"{"kind":"command_signaled","signal":0,"core_dumped":false}"#,
        r#"{"kind":"command_signaled","signal":-15,"core_dumped":false}"#,
        r#"{"kind":"command_signaled","signal":"15","core_dumped":false}"#,
        r#"{"kind":"command_signaled","signal":1.5,"core_dumped":false}"#,
        r#"{"kind":"command_signaled","signal":15,"core_dumped":false,"exit":143}"#,
        r#"{"kind":"command_signaled","signal":15,"signal":9,"core_dumped":false}"#,
        r#"{"kind":"command_signaled","core_dumped":false}"#,
        r#"{"kind":"command_signaled","signal":15}"#,
        r#"{"kind":"command_signaled","signal":15,"core_dumped":"no"}"#,
    ] {
        assert!(serde_json::from_str::<Completion>(json).is_err(), "{json}");
    }
    assert!(SignalNumber::new(0).is_err());
    assert!(SignalNumber::new(-1).is_err());
}
