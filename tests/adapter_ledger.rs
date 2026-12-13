use agentic_delivery_manager::{
    adapters::{contracts::*, journal::*, ledger::*, scope::*},
    load_factory,
    model::Node,
    run_store::{Archive, CommitFault, RunStore},
    runner::{ports::*, records::*},
};
use std::{collections::BTreeMap, path::Path, sync::Arc};
struct Fixture {
    root: tempfile::TempDir,
    store: RunStore,
    journal: AdapterJournal,
    request: DispatchRequest,
    launch: LaunchBinding,
}
impl Fixture {
    async fn new(limits: JournalLimits) -> Self {
        let root = tempfile::tempdir().unwrap();
        let header = FrozenRun::new(
            load_factory(Path::new("examples/proposal-factory")).unwrap(),
            "proposal-delivery",
            RunId::new("run").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let mut store = RunStore::create(root.path(), header.clone()).await.unwrap();
        let journal =
            AdapterJournal::create(root.path(), &header.run, "project", "environment", limits)
                .await
                .unwrap();
        let mut state = store.view().state.clone();
        let token = state.tokens.values().next().unwrap().clone();
        let (v, n) = state.allocate("visit").unwrap();
        let (op, _) = state.allocate("operation").unwrap();
        let (s, _) = state.allocate("session").unwrap();
        let visit = Visit {
            id: VisitId::new(v).unwrap(),
            ordinal: n,
            token: token.id.clone(),
            node: token.node,
            context: token.context,
            ancestry: token.ancestry,
            lineage: token.lineage,
            operation: Some(OperationId::new(op).unwrap()),
            question: None,
            session: Some(SessionId::new(s).unwrap()),
            status: VisitStatus::Intent,
            started: false,
            completion: None,
        };
        state.tokens.get_mut(&visit.token).unwrap().position = TokenPosition::Visiting {
            visit: visit.id.clone(),
        };
        state.visits.insert(visit.id.clone(), visit.clone());
        store
            .commit(state, Archive::default(), "intent")
            .await
            .unwrap();
        let Node::Agent {
            agent,
            session,
            outcomes,
            ..
        } = header.graph().node(&visit.node).unwrap()
        else {
            panic!("expected agent entry")
        };
        let definition = &header.factory.agents[agent];
        let skills = definition
            .skills
            .iter()
            .map(|n| (n.clone(), Arc::new(header.factory.skills[n].clone())))
            .collect::<BTreeMap<_, _>>();
        let request = DispatchRequest {
            key: OperationKey {
                run: header.run.clone(),
                operation: visit.operation.clone().unwrap(),
            },
            visit: visit.id,
            epoch: store.view().state.epoch,
            node: visit.node,
            context: visit.context,
            lineage: visit.lineage,
            kind: RequestKind::Agent {
                agent: agent.clone(),
                harness: definition.harness.clone(),
                instructions: definition.instructions.clone(),
                outcomes: outcomes.clone(),
                skills,
                policy: *session,
                session: visit.session.unwrap(),
            },
        };
        let launch = LaunchBinding {
            version: 1,
            project: header.project,
            environment: header.environment,
            factory_fingerprint: Sha256Digest::try_from(header.fingerprint).unwrap(),
            directory: DirectoryBinding {
                path: root.path().to_owned(),
                identity: "directory-instance".into(),
            },
            adapter: "pi".into(),
            profile: "fixture".into(),
            executable: ExecutableBinding {
                path: root.path().join("not-installed-pi"),
                content: Sha256Digest::bytes(b"fixture"),
                version: "fixture-1".into(),
            },
            model: Some(ModelBinding {
                provider: "provider".into(),
                model: "model".into(),
            }),
            tools: ["read".into()].into(),
            authority: "authority".into(),
            scope_profile: "fixture-scope".into(),
            credential_reference: Some("reference".into()),
            environment_reference: "env".into(),
        };
        Self {
            root,
            store,
            journal,
            request,
            launch,
        }
    }
    fn scope(&self) -> ScopeReference {
        let binding = OperationBinding::bind(&self.request, &self.launch).unwrap();
        ScopeReference {
            version: 1,
            instance: "owned-scope".into(),
            native_generation: "generation-1".into(),
            operation: self.request.key.clone(),
            request_digest: binding.request_digest().clone(),
        }
    }
    fn native(&self) -> NativeBinding {
        NativeBinding {
            scope: self.scope(),
            process: Some(ProcessIdentity {
                pid: 100,
                generation: "birth-1".into(),
            }),
            session: Some("native-session".into()),
            session_file: Some(self.root.path().join("session.jsonl")),
            request_reference: Some("prompt-1".into()),
        }
    }
    async fn close(self) {
        self.journal.close().await.unwrap();
        self.store.close().await.unwrap();
    }
}
#[tokio::test]
async fn admission_records_survive_reopen_without_inventing_current_running_or_never_started_proof()
{
    let f = Fixture::new(JournalLimits::default()).await;
    assert_eq!(
        f.journal.evidence(f.request.key.clone()).await.unwrap(),
        Evidence::NeverStarted
    );
    let record = f
        .journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    assert_eq!(record.stage, OperationStage::Prepared);
    assert_eq!(f.journal.registration().await.unwrap().operation_count, 1);
    f.journal
        .admit(f.request.key.clone(), f.request.epoch, f.scope())
        .await
        .unwrap();
    assert!(matches!(
        f.journal.evidence(f.request.key.clone()).await.unwrap(),
        Evidence::Unknown(_)
    ));
    f.journal
        .accepted(f.request.key.clone(), f.request.epoch, f.native())
        .await
        .unwrap();
    let scope = f.scope();
    let Fixture {
        root,
        store,
        journal,
        request,
        launch,
    } = f;
    journal.close().await.unwrap();
    let journal = AdapterJournal::open(root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    let record = &journal.snapshot().await.unwrap().operations[&request.key.operation];
    assert_eq!(record.scope.as_ref(), Some(&scope));
    assert_eq!(record.stage, OperationStage::Running);
    record.binding.verify(&request, &launch).unwrap();
    assert!(matches!(
        journal.evidence(request.key.clone()).await.unwrap(),
        Evidence::Unknown(_)
    ));
    assert!(
        journal
            .admit(request.key.clone(), request.epoch, scope)
            .await
            .is_err()
    );
    journal.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn journal_refuses_requests_that_differ_from_the_frozen_committed_intent() {
    let f = Fixture::new(JournalLimits::default()).await;
    let mut bad = f.request.clone();
    let RequestKind::Agent { instructions, .. } = &mut bad.kind else {
        unreachable!()
    };
    *instructions = "injected prompt".into();
    assert!(f.journal.prepare(bad, f.launch.clone()).await.is_err());
    assert_eq!(f.journal.registration().await.unwrap().operation_count, 0);
    let mut bad = f.request.clone();
    bad.key.operation = OperationId::new("uncommitted").unwrap();
    assert!(f.journal.prepare(bad, f.launch.clone()).await.is_err());
    let mut wrong = f.launch.clone();
    wrong.factory_fingerprint = Sha256Digest::bytes(b"other factory");
    assert!(f.journal.prepare(f.request.clone(), wrong).await.is_err());
    let record = f
        .journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    let duplicate = f
        .journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    assert_eq!(record, duplicate);
    assert_eq!(f.journal.registration().await.unwrap().operation_count, 1);
    f.close().await;
}
#[tokio::test]
async fn native_pid_session_and_scope_replacement_is_not_silent_attachment() {
    let f = Fixture::new(JournalLimits::default()).await;
    f.journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    let mut foreign = f.scope();
    foreign.request_digest = Sha256Digest::bytes(b"wrong operation");
    assert!(
        f.journal
            .admit(f.request.key.clone(), f.request.epoch, foreign)
            .await
            .is_err()
    );
    f.journal
        .admit(f.request.key.clone(), f.request.epoch, f.scope())
        .await
        .unwrap();
    let native = f.native();
    f.journal
        .accepted(f.request.key.clone(), f.request.epoch, native.clone())
        .await
        .unwrap();
    for field in 0..4 {
        let mut changed = native.clone();
        match field {
            0 => changed.process.as_mut().unwrap().generation = "pid-reused".into(),
            1 => changed.process.as_mut().unwrap().pid = 200,
            2 => changed.session = Some("other-session".into()),
            3 => changed.scope.native_generation = "different-scope-generation".into(),
            _ => unreachable!(),
        };
        assert!(
            f.journal
                .accepted(f.request.key.clone(), f.request.epoch, changed)
                .await
                .is_err()
        );
    }
    assert_eq!(
        f.journal.snapshot().await.unwrap().operations[&f.request.key.operation]
            .native
            .as_ref(),
        Some(&native)
    );
    f.close().await;
}
#[tokio::test]
async fn faults_before_during_and_after_admission_never_authorize_a_second_attempt() {
    for (fault, admitted) in [
        (CommitFault::Before, false),
        (CommitFault::During, false),
        (CommitFault::AfterCommit, true),
    ] {
        let f = Fixture::new(JournalLimits::default()).await;
        f.journal
            .prepare(f.request.clone(), f.launch.clone())
            .await
            .unwrap();
        f.journal.failure_injector().next_transition("admit", fault);
        assert!(
            f.journal
                .admit(f.request.key.clone(), f.request.epoch, f.scope())
                .await
                .is_err()
        );
        let record = &f.journal.snapshot().await.unwrap().operations[&f.request.key.operation];
        assert_eq!(
            record.stage,
            if admitted {
                OperationStage::Admitting
            } else {
                OperationStage::Prepared
            }
        );
        assert_eq!(
            matches!(
                f.journal.evidence(f.request.key.clone()).await.unwrap(),
                Evidence::NeverStarted
            ),
            !admitted
        );
        if admitted {
            assert!(
                f.journal
                    .admit(f.request.key.clone(), f.request.epoch, f.scope())
                    .await
                    .is_err()
            );
        }
        f.close().await;
    }
}
#[tokio::test]
async fn native_acceptance_faults_retain_only_committed_identity_and_require_reinspection() {
    for (fault, accepted) in [
        (CommitFault::Before, false),
        (CommitFault::During, false),
        (CommitFault::AfterCommit, true),
    ] {
        let f = Fixture::new(JournalLimits::default()).await;
        f.journal
            .prepare(f.request.clone(), f.launch.clone())
            .await
            .unwrap();
        f.journal
            .admit(f.request.key.clone(), f.request.epoch, f.scope())
            .await
            .unwrap();
        f.journal
            .failure_injector()
            .next_transition("native_acceptance", fault);
        assert!(
            f.journal
                .accepted(f.request.key.clone(), f.request.epoch, f.native())
                .await
                .is_err()
        );
        let snapshot = f.journal.snapshot().await.unwrap();
        assert_eq!(
            snapshot.operations[&f.request.key.operation]
                .native
                .is_some(),
            accepted
        );
        assert_eq!(
            snapshot.operations[&f.request.key.operation].stage,
            if accepted {
                OperationStage::Running
            } else {
                OperationStage::Admitting
            }
        );
        assert!(matches!(
            f.journal.evidence(f.request.key.clone()).await.unwrap(),
            Evidence::Unknown(_)
        ));
        f.close().await;
    }
}
#[tokio::test]
async fn replacement_epochs_claim_the_same_payload_and_stale_writers_are_refused() {
    let f = Fixture::new(JournalLimits::default()).await;
    let prior = f
        .journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    let Fixture {
        root,
        store,
        journal,
        mut request,
        launch,
    } = f;
    store.close().await.unwrap();
    let store = RunStore::open(root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    let old = request.clone();
    request.epoch = store.view().state.epoch;
    assert!(
        journal
            .prepare(request.clone(), launch.clone())
            .await
            .is_err()
    );
    let claimed = journal
        .claim(request.clone(), launch.clone())
        .await
        .unwrap();
    assert_eq!(
        claimed.binding.request_digest(),
        prior.binding.request_digest()
    );
    assert_eq!(claimed.binding.epoch(), request.epoch);
    let scope = ScopeReference {
        version: 1,
        instance: "scope".into(),
        native_generation: "birth".into(),
        operation: request.key.clone(),
        request_digest: claimed.binding.request_digest().clone(),
    };
    assert!(
        journal
            .admit(old.key.clone(), old.epoch, scope.clone())
            .await
            .is_err()
    );
    journal
        .admit(request.key, request.epoch, scope)
        .await
        .unwrap();
    journal.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn owned_input_facts_survive_writer_replacement_without_granting_new_input_authority() {
    use agentic_delivery_manager::adapters::inputs::*;
    let f = Fixture::new(JournalLimits::default()).await;
    f.journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    f.journal
        .admit(f.request.key.clone(), 1, f.scope())
        .await
        .unwrap();
    f.journal
        .accepted(f.request.key.clone(), 1, f.native())
        .await
        .unwrap();
    let input = NativeInput {
        version: 1,
        reference: "prompt-1".into(),
        scope: f.scope(),
        payload: Sha256Digest::bytes(b"the one original frame"),
        history_cursor: None,
        observed: false,
        state: InputState::Admitting,
    };
    f.journal
        .admit_input(f.request.key.clone(), 1, input.clone())
        .await
        .unwrap();
    let Fixture {
        root,
        store,
        journal,
        mut request,
        launch,
    } = f;
    store.close().await.unwrap();
    let store = RunStore::open(root.path(), &request.key.run, "project", "environment")
        .await
        .unwrap();
    assert!(
        journal
            .input_status(
                request.key.clone(),
                1,
                input.reference.clone(),
                input.scope.clone(),
                InputState::Accepted {
                    disposition: InputAcceptance::Started
                }
            )
            .await
            .is_err()
    );
    assert_eq!(journal.controller_epoch(), 2);
    let accepted = journal
        .report_input(
            request.key.clone(),
            input.identity(),
            Some(InputState::Accepted {
                disposition: InputAcceptance::Started,
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        accepted.binding.epoch(),
        1,
        "a native fact does not implicitly claim controller authority"
    );
    request.epoch = 2;
    journal.claim(request.clone(), launch).await.unwrap();
    let observed = journal
        .report_input(request.key.clone(), input.identity(), None)
        .await
        .unwrap();
    assert!(observed.current_input().unwrap().observed);
    for field in 0..3 {
        let mut bad = input.identity();
        match field {
            0 => bad.payload = Sha256Digest::bytes(b"another frame"),
            1 => bad.scope.native_generation = "other-child".into(),
            _ => bad.reference = "other-request".into(),
        };
        assert!(
            journal
                .report_input(request.key.clone(), bad, None)
                .await
                .is_err()
        );
    }
    assert!(
        journal
            .report_input(
                request.key.clone(),
                input.identity(),
                Some(InputState::NeverWritten)
            )
            .await
            .is_err()
    );
    assert_eq!(
        journal.snapshot().await.unwrap().operations[&request.key.operation],
        observed
    );
    journal.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn deleted_or_oversized_rows_do_not_turn_into_never_started_proof() {
    let f = Fixture::new(JournalLimits::default()).await;
    f.journal
        .prepare(f.request.clone(), f.launch.clone())
        .await
        .unwrap();
    let path = f.journal.directory().join("adapter.sqlite3");
    let Fixture {
        root,
        store,
        journal,
        request,
        ..
    } = f;
    journal.close().await.unwrap();
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute("DELETE FROM operations", []).unwrap();
    drop(db);
    assert!(
        AdapterJournal::open(root.path(), &request.key.run, "project", "environment")
            .await
            .is_err()
    );
    store.close().await.unwrap();
    let f = Fixture::new(JournalLimits {
        max_record_bytes: 10,
        ..JournalLimits::default()
    })
    .await;
    assert!(
        f.journal
            .prepare(f.request.clone(), f.launch.clone())
            .await
            .is_err()
    );
    assert_eq!(f.journal.registration().await.unwrap().operation_count, 0);
    f.close().await;
}
