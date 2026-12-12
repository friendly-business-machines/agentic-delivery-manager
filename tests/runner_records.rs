use agentic_delivery_manager::{
    decisions::{ExecutionContext, TraversalCounts},
    load_factory,
    runner::records::*,
};
use std::path::Path;
fn header() -> FrozenRun {
    FrozenRun::new(
        load_factory(Path::new("examples/proposal-factory")).unwrap(),
        "proposal-delivery",
        RunId::new("run").unwrap(),
        ProposalId::new("proposal").unwrap(),
        "project",
        "environment",
    )
    .unwrap()
}
#[test]
fn identities_and_frontier_roundtrip_and_reject_inconsistent_records() {
    let h = header();
    let state = RunState::initial(&h).unwrap();
    state.validate(&h).unwrap();
    let encoded = serde_json::to_vec(&state).unwrap();
    assert_eq!(serde_json::from_slice::<RunState>(&encoded).unwrap(), state);
    assert_eq!(
        serde_json::from_slice::<FrozenRun>(&serde_json::to_vec(&h).unwrap()).unwrap(),
        h
    );
    for bad in ["", "   ", &"x".repeat(257)] {
        assert!(RunId::new(bad).is_err());
    }
    assert!(serde_json::from_str::<VisitId>("\"\"").is_err());
    let mut bad = state.clone();
    bad.tokens.values_mut().next().unwrap().node = "missing".into();
    assert!(bad.validate(&h).is_err());
    let mut bad = state.clone();
    bad.next_sequence = 1;
    assert!(bad.validate(&h).is_err());
    let mut bad = state;
    bad.tokens.values_mut().next().unwrap().position = TokenPosition::Visiting {
        visit: VisitId::new("visit-2").unwrap(),
    };
    assert!(bad.validate(&h).is_err());
}
#[test]
fn round_and_question_records_preserve_ownership_and_reject_branch_bypasses() {
    use agentic_delivery_manager::model::Node;
    use std::collections::{BTreeMap, BTreeSet};
    let h = header();
    for node in ["test", "review", "checked"] {
        let mut bypass = RunState::initial(&h).unwrap();
        bypass.tokens.values_mut().next().unwrap().node = node.into();
        assert!(bypass.validate(&h).is_err(), "{node}");
    }
    let mut state = RunState::initial(&h).unwrap();
    let parent = state.tokens.keys().next().unwrap().clone();
    let round_id = RoundId::new("round-3").unwrap();
    let root = state.tokens.get_mut(&parent).unwrap();
    root.node = "checks".into();
    root.position = TokenPosition::WaitingRound {
        round: round_id.clone(),
    };
    let mut children = BTreeMap::new();
    for (entry, id) in [("test", "token-4"), ("review", "token-5")] {
        let token_id = TokenId::new(id).unwrap();
        state.tokens.insert(
            token_id.clone(),
            Token {
                id: token_id.clone(),
                node: entry.into(),
                context: VisitContext {
                    proposal: h.proposal.clone(),
                    task: None,
                },
                ancestry: vec![round_id.clone()],
                lineage: vec![Branch {
                    fork: "checks".into(),
                    entry: entry.into(),
                }],
                position: TokenPosition::Ready,
            },
        );
        children.insert(entry.into(), token_id);
    }
    state.rounds.insert(
        round_id.clone(),
        Round {
            id: round_id.clone(),
            fork_visit: VisitId::new("visit-2").unwrap(),
            fork: "checks".into(),
            join: "checked".into(),
            parent,
            children,
            arrived: BTreeSet::new(),
            abandoned: false,
        },
    );
    state.next_sequence = 6;
    state.validate(&h).unwrap();
    assert_eq!(
        serde_json::from_slice::<RunState>(&serde_json::to_vec(&state).unwrap()).unwrap(),
        state
    );
    let mut bad = state;
    bad.tokens
        .get_mut(&TokenId::new("token-4").unwrap())
        .unwrap()
        .node = "review".into();
    assert!(bad.validate(&h).is_err());
    let mut state = RunState::initial(&h).unwrap();
    let root = state.tokens.values_mut().next().unwrap();
    root.node = "no_ready".into();
    let visit_id = VisitId::new("visit-2").unwrap();
    let question_id = QuestionId::new("question-3").unwrap();
    root.position = TokenPosition::Visiting {
        visit: visit_id.clone(),
    };
    let visit = Visit {
        id: visit_id.clone(),
        ordinal: 2,
        token: root.id.clone(),
        node: root.node.clone(),
        context: root.context.clone(),
        ancestry: vec![],
        lineage: vec![],
        operation: None,
        question: Some(question_id.clone()),
        session: None,
        status: VisitStatus::Running,
        started: false,
        completion: None,
    };
    let Node::Human {
        question, choices, ..
    } = h.graph().node("no_ready").unwrap()
    else {
        panic!()
    };
    state.visits.insert(visit_id.clone(), visit);
    state.questions.insert(
        question_id.clone(),
        Question {
            id: question_id.clone(),
            visit: visit_id,
            question: question.clone(),
            choices: choices.clone(),
            answer: None,
        },
    );
    state.next_sequence = 4;
    state.phase = Phase::Waiting;
    state.validate(&h).unwrap();
    assert_eq!(
        serde_json::from_slice::<RunState>(&serde_json::to_vec(&state).unwrap()).unwrap(),
        state
    );
    state.questions.get_mut(&question_id).unwrap().answer = Some("invented".into());
    assert!(state.validate(&h).is_err());
}

#[test]
fn runtime_durations_preserve_subseconds_and_reject_overflow() {
    let h = header();
    let mut state = RunState::initial(&h).unwrap();
    state.runtime.consumed = std::time::Duration::new(9, 123_456_789);
    let mut json = serde_json::to_value(&state).unwrap();
    let decoded: RunState = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(decoded.runtime.consumed, state.runtime.consumed);
    decoded.validate(&h).unwrap();
    json["runtime"]["consumed"]["secs"] = serde_json::json!(u64::MAX);
    json["runtime"]["consumed"]["nanos"] = serde_json::json!(2_000_000_000u32);
    assert!(serde_json::from_value::<RunState>(json).is_err());
}

#[test]
fn portable_counters_preserve_allowances_and_reject_duplicate_or_invalid_rows() {
    let h = header();
    let g = h.graph();
    let route = g
        .routes
        .iter()
        .find(|r| r.max_traversals.is_some())
        .unwrap();
    let context = ExecutionContext {
        run: "run",
        proposal: "proposal",
        task: Some("task"),
    };
    let mut counts = TraversalCounts::default();
    counts
        .take(g, &route.source, Some(&route.outcome), &context)
        .unwrap();
    let rows = counts.records();
    let decoded: Vec<_> = serde_json::from_slice(&serde_json::to_vec(&rows).unwrap()).unwrap();
    assert_eq!(
        TraversalCounts::restore(&decoded, [g]).unwrap().records(),
        rows
    );
    assert!(TraversalCounts::restore(&[rows[0].clone(), rows[0].clone()], [g]).is_err());
    for mutate in 0..4 {
        let mut row = rows[0].clone();
        match mutate {
            0 => row.count = 0,
            1 => row.count = u64::MAX,
            2 => row.source = "unknown".into(),
            _ => row.identity.clear(),
        }
        assert!(TraversalCounts::restore(&[row], [g]).is_err());
    }
}
