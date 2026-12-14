use agentic_delivery_manager::{
    adapters::{contracts::*, journal::*, ledger::*, receipts::*, scope::*},
    load_factory,
    model::*,
    run_store::{Archive, RunStore},
    runner::{ports::*, records::*},
};
use std::{collections::BTreeMap, path::Path, sync::Arc};
pub struct Fixture {
    pub root: tempfile::TempDir,
    pub store: Option<RunStore>,
    pub journal: Arc<AdapterJournal>,
    pub request: DispatchRequest,
    pub launch: LaunchBinding,
    pub completion: Completion,
    pub proof: CompletionProof,
}
impl Fixture {
    pub async fn new() -> Self {
        Self::with_acceptance(true).await
    }
    pub async fn with_acceptance(accept_native: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut factory = load_factory(Path::new("examples/proposal-factory")).unwrap();
        let graph = Workflow {
            id: "receipt-fixture".into(),
            entry: "work".into(),
            nodes: vec![
                Node::Agent {
                    id: "work".into(),
                    agent: "coordinator".into(),
                    outcomes: vec!["done".into()],
                    context: Context::Proposal,
                    session: SessionPolicy::Fresh,
                },
                Node::Terminal {
                    id: "done".into(),
                    label: "Done".into(),
                    result: TerminalResult::Succeeded,
                },
            ],
            routes: vec![Route {
                source: "work".into(),
                outcome: "done".into(),
                target: "done".into(),
                max_traversals: Some(3),
                limit_scope: Some(Context::Proposal),
                on_limit: None,
            }],
            max_runtime_seconds: None,
            count_human_wait: false,
            on_runtime_limit: None,
            triggers: vec![],
            backlog: None,
        };
        factory.workflows.clear();
        factory.workflows.insert(
            graph.id.clone(),
            SourcedWorkflow {
                source: "receipt-fixture".into(),
                graph,
            },
        );
        let header = FrozenRun::new(
            factory,
            "receipt-fixture",
            RunId::new("run").unwrap(),
            ProposalId::new("proposal").unwrap(),
            "project",
            "environment",
        )
        .unwrap();
        let mut store = RunStore::create(root.path(), header.clone()).await.unwrap();
        let journal = Arc::new(
            AdapterJournal::create(
                root.path(),
                &header.run,
                "project",
                "environment",
                JournalLimits::default(),
            )
            .await
            .unwrap(),
        );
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
        let agent = &header.factory.agents["coordinator"];
        let request = DispatchRequest {
            key: OperationKey {
                run: header.run.clone(),
                operation: visit.operation.unwrap(),
            },
            visit: visit.id,
            epoch: store.view().state.epoch,
            node: "work".into(),
            context: visit.context,
            lineage: visit.lineage,
            kind: RequestKind::Agent {
                agent: "coordinator".into(),
                harness: agent.harness.clone(),
                instructions: agent.instructions.clone(),
                outcomes: vec!["done".into()],
                skills: agent
                    .skills
                    .iter()
                    .map(|n| (n.clone(), Arc::new(header.factory.skills[n].clone())))
                    .collect::<BTreeMap<_, _>>(),
                policy: SessionPolicy::Fresh,
                session: visit.session.unwrap(),
            },
        };
        let launch = LaunchBinding {
            version: 1,
            project: "project".into(),
            environment: "environment".into(),
            factory_fingerprint: Sha256Digest::try_from(header.fingerprint).unwrap(),
            directory: DirectoryBinding {
                path: root.path().to_owned(),
                identity: "dir".into(),
            },
            adapter: "pi".into(),
            profile: "fixture".into(),
            executable: ExecutableBinding {
                path: root.path().join("not-installed-pi"),
                content: Sha256Digest::bytes(b"fixture"),
                version: "fixture".into(),
            },
            model: Some(ModelBinding {
                provider: "provider".into(),
                model: "model".into(),
            }),
            tools: ["read".into()].into(),
            authority: "authority".into(),
            scope_profile: "scope".into(),
            credential_reference: Some("reference".into()),
            environment_reference: "env".into(),
        };
        let record = journal
            .prepare(request.clone(), launch.clone())
            .await
            .unwrap();
        let scope = ScopeReference {
            version: 1,
            instance: "scope".into(),
            native_generation: "native-generation".into(),
            operation: request.key.clone(),
            request_digest: record.binding.request_digest().clone(),
        };
        journal
            .admit(request.key.clone(), request.epoch, scope.clone())
            .await
            .unwrap();
        if accept_native {
            journal
                .accepted(
                    request.key.clone(),
                    request.epoch,
                    NativeBinding {
                        scope: scope.clone(),
                        process: Some(ProcessIdentity {
                            pid: 100,
                            generation: "birth".into(),
                        }),
                        session: Some("session".into()),
                        session_file: Some(root.path().join("session")),
                        request_reference: Some("prompt-1".into()),
                    },
                )
                .await
                .unwrap();
        }
        let completion = Completion::Agent {
            outcome: "done".into(),
        };
        let proof = CompletionProof {
            scope: ScopeObservation {
                scope,
                state: ScopeState::Quiescent { continuable: false },
            },
            terminal: NativeTerminal::AgentSettled {
                request_reference: "prompt-1".into(),
                aborted: false,
            },
        };
        Self {
            root,
            store: Some(store),
            journal,
            request,
            launch,
            completion,
            proof,
        }
    }
    pub async fn record_completion(&self) {
        self.journal
            .complete(
                self.request.key.clone(),
                self.request.epoch,
                self.completion.clone(),
                self.proof.clone(),
            )
            .await
            .unwrap();
    }
    pub async fn close(mut self) {
        if let Some(store) = self.store.take() {
            store.close().await.unwrap();
        }
        match Arc::try_unwrap(self.journal) {
            Ok(j) => j.close().await.unwrap(),
            Err(_) => panic!("journal still has external owners"),
        }
    }
}
