use agentic_delivery_manager::{
    issues::*,
    triggers::{Backlog, observations::*},
};
use std::collections::BTreeSet;
fn matches(n: u64) -> BTreeSet<IssueRef> {
    BTreeSet::from([IssueRef {
        connection: "github".into(),
        provider: Provider::Github,
        scope: IssueScope::Repository {
            owner: "example".into(),
            repository: "project".into(),
        },
        native: NativeIssueId::Number {
            number: n,
            api_id: None,
        },
    }])
}
fn update(
    state: &ObservationState,
    set: &BTreeSet<IssueRef>,
    backlog: Backlog,
    reentry: bool,
) -> ObservationUpdate {
    state.prepare(set, backlog, reentry, 100, 100).unwrap()
}
#[test]
fn default_startup_and_restart_ignore_existing_backlog_including_downtime_matches() {
    let first = update(
        &ObservationState::default(),
        &matches(1),
        Backlog::Ignore,
        true,
    );
    assert!(first.activate.is_empty());
    assert_eq!(first.next.matching, matches(1));
    let restart = update(
        &ObservationState::default(),
        &matches(2),
        Backlog::Ignore,
        true,
    );
    assert!(restart.activate.is_empty());
    let first_include = update(
        &ObservationState::default(),
        &matches(1),
        Backlog::Include,
        true,
    );
    assert_eq!(first_include.activate.len(), 1);
    let restart_include = update(
        &ObservationState::default(),
        &matches(1),
        Backlog::Include,
        true,
    );
    assert_eq!(
        restart_include.activate.len(),
        1,
        "earlier executions are not a backlog eligibility filter"
    );
}
#[test]
fn new_matches_do_not_depend_on_creation_date_and_constant_positive_state_does_not_repeat() {
    let startup = update(
        &ObservationState::default(),
        &BTreeSet::new(),
        Backlog::Ignore,
        true,
    );
    let appeared = update(&startup.next, &matches(42), Backlog::Ignore, true);
    assert_eq!(appeared.activate.len(), 1);
    let still = update(&appeared.next, &matches(42), Backlog::Ignore, true);
    assert!(still.activate.is_empty());
    // Removal/re-addition between polls is indistinguishable from `still`.
    assert_eq!(
        update(&still.next, &matches(42), Backlog::Ignore, true)
            .activate
            .len(),
        0
    );
}
#[test]
fn observed_reentry_is_allowed_by_default_and_can_be_disabled_in_workflow_settings() {
    for reentry in [true, false] {
        let startup = update(
            &ObservationState::default(),
            &matches(42),
            Backlog::Include,
            reentry,
        );
        let left = update(&startup.next, &BTreeSet::new(), Backlog::Ignore, reentry);
        let returned = update(&left.next, &matches(42), Backlog::Ignore, reentry);
        assert_eq!(returned.activate.len(), usize::from(reentry));
        // No prior run phase, claim, success or failure is consulted.
        let mut other = matches(43);
        other.extend(matches(42));
        let new = update(&returned.next, &other, Backlog::Ignore, reentry);
        assert_eq!(new.activate.len(), 1);
    }
}
#[test]
fn a_backlog_larger_than_pending_capacity_is_admitted_in_bounded_batches() {
    let mut backlog = matches(1);
    backlog.extend(matches(2));
    backlog.extend(matches(3));
    let mut state = ObservationState::default();
    let mut accepted = BTreeSet::new();
    for _ in 0..3 {
        let update = state
            .prepare(&backlog, Backlog::Include, false, 100, 1)
            .unwrap();
        assert_eq!(update.activate.len(), 1);
        accepted.extend(update.activate);
        state = update.next;
    }
    assert_eq!(accepted, backlog);
    assert!(
        state
            .prepare(&backlog, Backlog::Include, false, 100, 1)
            .unwrap()
            .activate
            .is_empty()
    );
}
#[test]
fn capacity_and_unknown_reads_cannot_consume_or_reset_observed_state() {
    let startup = update(
        &ObservationState::default(),
        &BTreeSet::new(),
        Backlog::Ignore,
        true,
    );
    let before = startup.next.clone();
    assert!(
        before
            .prepare(&matches(1), Backlog::Ignore, true, 100, 0)
            .is_err()
    );
    assert_eq!(before, startup.next);
    assert_eq!(
        update(&before, &matches(1), Backlog::Ignore, true)
            .activate
            .len(),
        1
    );
    assert!(
        before
            .prepare(&matches(1), Backlog::Ignore, true, 0, 100)
            .is_err()
    );
    let accepted = update(&before, &matches(1), Backlog::Ignore, true).next;
    // A failed/incomplete scan never supplies a successful negative observation.
    assert!(
        update(&accepted, &matches(1), Backlog::Ignore, true)
            .activate
            .is_empty()
    );
    let mut changed_metadata = matches(1).into_iter().next().unwrap();
    if let NativeIssueId::Number { api_id, .. } = &mut changed_metadata.native {
        *api_id = Some("late-metadata".into());
    }
    assert!(
        update(
            &accepted,
            &BTreeSet::from([changed_metadata]),
            Backlog::Ignore,
            true
        )
        .activate
        .is_empty()
    );
}
