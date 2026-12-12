# Tasks

These tasks implement only the reviewed runner-library and fake-adapter slice. The roadmap's later production integrations are not acceptance work for this change. All tasks remain pending until a separate apply request.

## 1. Execution records and fake boundaries

- [x] 1.1 Add compatible pinned Tokio and bundled SQLite dependencies and the runner/store module boundaries; verify `cargo check --all-targets` with Rust 1.96, exercise a real database transaction in a compatibility test, and record native build requirements.
- [x] 1.2 Define distinct execution identities, immutable visit contexts, frontier/round/question records, and portable counter snapshot/restore records; verify round trips, duplicate/inconsistent record rejection, and unchanged behavior of all existing pure decision tests.
- [x] 1.3 Define execution, context-provider, clock, and control ports with scripted fakes whose operation evidence outlives a controller; verify never-started, running/resumable, completed, suspended, and unknown responses without a real command, harness, human frontend, or network call.
- [x] 1.4 Start `docs/delivery-runner.md` and a runner-specific scenario-to-test checklist with the identity and fake-port contracts; verify examples and referenced tests match the implemented API and clearly distinguish proposed future adapters from shipped fakes.

## 2. Transactional run storage

- [x] 2.1 Implement state format version 1, private run directories, frozen-factory records, and creation/open validation; verify invalid workflow/graph, unsupported versions, mismatched fingerprints, malformed references, and unsupported path encodings fail before dispatch without lossy identity keys.
- [x] 2.2 Implement atomic intent and transition transactions with once-only receipts, counters, frontier changes, round facts, runtime checkpoints, and revisions; verify injected failures leave either the prior state or the whole transaction and no adapter is called before its intent commits.
- [x] 2.3 Add lifetime OS-backed writer locking, writer epochs, stale-revision rejection, and consistent read-only views; verify competing controllers cannot both write, readers observe complete revisions, and a test helper's death releases ownership without permitting stale events to advance progress.
- [x] 2.4 Implement inspection of active state and attributable visit/receipt history without opening adapter connections; verify selected skills/prompts and frozen graph survive source edits/deletions, inspection never advances work, and copied stores with mismatched project/environment identities cannot resume.
- [x] 2.5 Write `docs/local-run-state.md` and extend the scenario checklist for the store; verify it documents SQLite sidecars, private-state handling, format compatibility, local-only locking, failure behavior, and the tests proving each implemented storage contract.

## 3. Prescribed graph execution

- [x] 3.1 Implement the single-owner coordinator and committed reducer over frozen graphs with bounded channels/in-flight dispatch and cooperative yielding; verify terminal-only graphs, repeated loop visits, exact outcome routing, all mechanical command results, invalid/conflicting completions, duplicate receipts, and responsive receipt/stop processing under capacity pressure.
- [x] 3.2 Integrate the supplied task-context provider and fake agent session registry; verify missing bindings block dispatch, sibling task changes are isolated, visits retain immutable contexts, fresh sessions differ on new visits, task/agent/lineage reuse is isolated, and each agent receives exactly its selected captured skills.
- [x] 3.3 Implement fork/round creation, concurrent child scheduling, nested ancestry, durable arrival receipts, and once-only join release; verify independent branches start before either completes, inner joins precede outer arrivals, partial joins persist, and stale/foreign rounds cannot release a continuation.
- [x] 3.4 Implement stable pending human questions and simulated choice submission through the control port; verify absent input stays pending, siblings can finish, obsolete/unknown choices fail, and choices accepted during a stop cannot dispatch successors before resume.
- [x] 3.5 Integrate durable scoped caps and declared pathway handlers; verify three permitted rework traversals, denied fourth after restart, distinct task versus shared proposal allowances, concurrent counter races, unchanged exhausted counts under handlers, and no cap bypass on resume.
- [x] 3.6 Extend runner documentation and the scenario checklist with tested token, context, session, parallel, human, outcome, and pathway-limit behavior; verify the documented traces match fake-driven test traces and add no Python schema or real execution command.

## 4. Runtime accounting and stop barriers

- [x] 4.1 Implement monotonic runtime modes, checked duration serialization, periodic checkpoints, and deadline observation; verify human-only exclusion, explicit human-wait inclusion, mixed human/nonhuman parallel work counted once, excluded administrative/downtime intervals, and disclosed unmeasured crash-tail accounting.
- [x] 4.2 Implement administrative pause/shutdown holds, quiescence confirmation, finite cancellation grace, and resume without replacing visits; verify new dispatch stops immediately, cancellation delay remains chargeable, missing acknowledgements do not report a completed pause, and completed siblings remain intact.
- [x] 4.3 Implement latched runtime exhaustion, normal-round abandonment, cancellation-before-handler dispatch, and terminal/expiry ordering; verify no-handler pause, once-only handler continuation, stale result rejection, no budget reset after restart, and administrative holds taking precedence over pending handler dispatch.
- [x] 4.4 Document clock modes, effective pause boundaries, cooperative precision, the spent-budget handler semantics, and the stop/reconciliation states; verify worked timing examples with controlled-time tests and extend the scenario checklist with those concrete references.

## 5. Same-environment restart and failure recovery

- [x] 5.1 Reopen only validated matching run stores, acquire a new writer epoch, and reconcile every unfinished operation before normal dispatch; verify completion-before-receipt recovery, reattachment to existing operations/sessions, authoritative never-started dispatch under the same intent, and unknown-state blocking without automatic command retry.
- [x] 5.2 Restore pending human visits, task bindings, partial nested rounds, capped allowances, completed runs, and runtime-handler progress; verify identities and completed facts stay stable and a checkpointed nine-second run with a ten-second budget expires after one further chargeable second regardless of downtime.
- [x] 5.3 Stop advancement on unconfirmed storage results and attempt best-effort suspension; verify intent/receipt/pause/terminal commit failures do not release successors or acknowledge false durability, and a reopened controller consults committed state rather than volatile assumptions.
- [x] 5.4 Extend local-state and runner documentation with the evidence-based reconciliation table, ambiguous-effect limitations, and failure/restart traces; verify all examples are backed by fakes that survive controller replacement and the scenario checklist names the recovery tests.

## 6. Integrated acceptance

- [x] 6.1 Add an end-to-end fake-driven acceptance fixture combining a task loop, parallel work, human waiting, scoped limits, pause/restart, and runtime handling; verify uninterrupted versus checkpoint/restart traces at intent, adapter-start, receipt, join, pause, and handler boundaries, and enforce complete scenario-to-test coverage from active or archived delta specs.
- [x] 6.2 Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, strict OpenSpec validation for this change and main specs, and the existing example validation command; verify all original regressions still pass and the validation CLI creates no run store or delivery side effects.
- [x] 6.3 Review the delivered slice against the proposal and roadmap; verify no real harness/command/human adapter, live Beads integration, Git worktree manager, configuration replacement, TUI, daemon, or unsupported exactly-once claim was introduced, and update the roadmap to the accurately verified implementation status without archiving automatically.

## 7. Verification corrections

- [x] 7.1 Fix C1: preempt stalled inspection clients when stopping or storage results become unconfirmed, attempt suspension under the original operation identity, and retain quiescence barriers; add pause/shutdown/runtime-expiry/storage-failure regressions and rerun acceptance checks.
- [x] 7.2 Fix C2: preserve effective automatic pauses across temporary reconciliation phases and repeated controller replacement, never reattach paused siblings without a permitted explicit resume, and verify exhausted counters/round/session identities remain unchanged; update the coverage/recovery documentation and rerun acceptance checks.

## Workflow follow-up

- Present these planning artifacts for review and obtain a separate apply request before changing Rust code or dependencies.
- Present implementation and verification results before requesting archive authorization.
- Sync the two new capabilities and archive only through the normal approved workflow; verify scenario coverage after the archive move.
- Plan execution adapters next, followed by Beads coordination, repository/configuration operations, and the TUI as recorded in `docs/roadmap.md`; do not start those changes automatically.
