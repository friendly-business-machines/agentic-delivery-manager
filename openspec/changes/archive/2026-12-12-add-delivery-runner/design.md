# Design

## Context

See `proposal.md` for motivation and `specs/` for the proposed behavior contract. The delivered package has no scheduler, execution adapters, run store, or Tokio dependency. The current CLI in `src/main.rs` only validates definitions.

Relevant existing seams:

- `src/loader.rs` returns an owned `ResolvedFactory`; `src/model.rs` already serializes its graph, prompts, selected skills, sources, and API/interpreter versions and computes a fingerprint.
- `src/decisions.rs` implements exact outcome resolution, mechanical command outcomes, scoped traversal caps, and current-round join checks. Its counters are private in-memory tuple-keyed data, not a durable representation.
- `src/validation.rs` checks structural parallel regions, including workflow entries and runtime handlers. The runner must preserve these invariants when creating execution tokens.
- `tests/decisions.rs` and `tests/graphs.rs` provide fixtures to extend; the existing 64 tests cover definitions and pure decisions, not actual run recovery.

The confirmed product sequence is in `docs/roadmap.md`. The earlier archived design, section 8, remains the source for agreed execution constraints. The user has additionally confirmed exclusion of administrative pauses and ADM downtime, and continued runtime accounting while a human waits alongside nonhuman work.

The architecture and interfaces below are proposed for review. In particular, SQLite, the library-only surface, counter persistence, task-context port, and cancellation/recovery boundaries are not earlier user decisions being presented as settled implementation facts.

## Goals / Non-Goals

**Goals:**
- Separate deterministic execution-state transitions from asynchronous adapter work and storage.
- Make every dispatch and accepted completion attributable to an immutable visit and durable revision.
- Preserve enough identity and evidence to reconcile interrupted work without inferring that a persisted intent proves execution.
- Prove the concurrency, clock, and restart contracts locally with deterministic fake ports and failure injection.

**Non-Goals:**
- Do not expose a production `adm run`, change the Python declaration format, or modify existing definition semantics.
- Do not implement Pi transport, real processes, terminal input, Beads task selection/claims, Git isolation, configuration replacement, or a TUI.
- Do not promise distributed ownership, exactly-once external effects, hard process termination, or automatic restoration on another machine.

## Decisions

### 1. A library runner with a serialized state owner

Add proposed modules under `src/runner/` for execution state, reduction, coordination, ports, and clock accounting, and `src/run_store/` for durable records and the store. Keep `src/decisions.rs` side-effect-free and `src/main.rs` validation-only.

A Tokio coordinator is the sole state owner for each run. It receives typed control inputs and adapter events over bounded channels, computes a candidate transition, commits it, and only then releases new dispatches or acknowledgements. Adapter operations can be concurrent; state commits are serialized. Blocking database work runs outside Tokio scheduler threads through one bounded store worker.

Use a positive host-configured in-flight bound; propose 32 operations, a 256-event input queue, and a finite structural-step batch before yielding. These are proposed resource defaults, not Python settings or hard process-memory limits. Human questions consume no adapter execution slot. A full dispatch queue must not prevent receipts or stop requests from being processed.

Alternative: one async task mutating shared run state per branch. Rejected because receipt/counter/join transactions and stop barriers become harder to order and recover. Alternative: add a public fake-run CLI. Deferred so simulated execution cannot be mistaken for production delivery support.

### 2. Identities, contexts, and the execution frontier

Use distinct owned identity types for run, token, visit, operation, question, and round. A visit identifies one entry to a graph node. Its operation identity is allocated and committed before dispatch. Retransmission or reconciliation retains that identity; traversing a loop creates a new visit. A writer epoch distinguishes observers across controller restarts without replacing operation identities.

The frontier is a set of tokens, not a single current-node field. Each token holds its proposal, optional task binding, node position, pending transition, and enclosing round ancestry. Context is copied into each new visit and then immutable.

A supplied coordination port resolves task context before each new task-context dispatch. It receives the token and inherited candidate binding and returns an explicit binding or a context-needed response. Missing context blocks that token; it is not inferred from node names, role names, or agent prose. The fake context provider scripts these decisions. This is an internal coordination seam, not a new workflow node, output-binding schema, or live Beads selection protocol.

Fork children inherit the parent's context as a candidate; coordination can supply distinct task bindings for separate branches. Sibling bindings are independent. At join, the suspended parent token resumes with its own context, not an arbitrary child's binding. Restoring an existing visit never asks for a replacement task binding.

Alternative: one mutable global current task. Rejected because sibling branches could silently change each other's counters and sessions. Alternative: invent task-selection fields in the Python API now. Deferred to Beads coordination without preventing explicit contexts in this runner.

### 3. State reduction, receipts, and durable control flow

Represent run phases as running, waiting, stopping, paused, reconciling, reconciliation-required, and completed; waiting details and pending work live on tokens. Expose storage failure separately when a new durable phase cannot be written. A diagnostic must not label the last stored running record as a successfully persisted pause.

The reducer plans changes over the frozen graph using the existing pure routing/cap/join semantics. A completion transaction commits the accepted receipt, visit state, counter changes, frontier changes, round receipts, runtime checkpoint, and revision together. Never mutate the authoritative in-memory counter set before its transaction succeeds.

Use stable event identities and a unique receipt record per operation/question. Exact duplicate facts are idempotent; conflicting or unrelated facts are rejected. An invalid outcome does not select a fallback; retain its diagnostic and suspend normal advancement through the same stop/reconciliation machinery when intervention is needed. Completed runs remain immutable to late events.

Expose counter snapshots as explicit validated records, not JSON maps keyed by Rust tuples. Preserve the current counter key semantics: run, workflow, route source/outcome, scope, and scope identity. Add export/restore support without changing existing public pure decisions. Concurrent completions sharing a proposal allowance are evaluated against successive committed revisions, preventing overshoot.

A cap without a handler leaves its accepted node completion and pending transition recorded and requests run-wide suspension. Reopening or resuming does not bypass that cap; no force-reset control is added. A declared pathway handler is a normal, containment-checked transition and does not consume a denied traversal.

Alternative: save only current nodes and rerun earlier nodes to reconstruct state. Rejected because loops, counters, sessions, and partially completed joins cannot be safely reconstructed that way.

### 4. Forks, joins, questions, and session references

A fork transaction records its round, all child tokens, and the waiting parent before any branch dispatch. Each child reaches only its owning join. Nested forks add ancestry; child round completion resumes its waiting parent branch. All current-round arrivals and the once-only join release are durable. Older rounds and obsolete observer epochs cannot contribute new progress.

Human activation creates a durable question and pending visit without calling stdin or launching an agent. Simulated choices enter through the control port. Choice identities must match the active question. A choice received during a stop can be persisted as a pending fact, but it cannot release new work until the stop/administrative hold permits it.

Agent requests contain only that agent's captured instructions, explicitly selected skills, context, session policy, and operation identity, not the full factory skill catalog. Skill resources are shared immutable data rather than repeatedly copied per visit.

A fresh-policy new visit requests a new session. For `reuse_task`, propose a session registry keyed by run, task, agent, and stable branch lineage. Lineage identifies the branch path, not the current round, allowing later sequential rounds to reuse the task-local session without concurrent siblings sharing it. Persist session references and adapter operation handles when known. An interrupted visit uses its own preserved operation/session even under fresh policy; it is not a new visit.

Alternative: key sessions by role or task alone. Rejected because distinct agents and concurrent branches could share a mutable conversation accidentally. Actual Pi session presentation and transient-connection backoff remain adapter work.

### 5. Fake ports establish a recovery contract, not real integrations

Provide scripted agent/command adapters, a fake task-context provider, simulated human-choice inputs, and controlled time. The adapter port supports start, inspect, reattach/resume, and suspend/cancel under a stable operation identity. Transport failures are not command launch errors or agent business outcomes.

Inspection results distinguish:

| Evidence | Runner action |
| --- | --- |
| Authoritatively never started | Dispatch the existing committed intent; do not allocate a replacement command attempt |
| Completed with an attributable receipt | Commit the original visit's result without starting another operation |
| Existing operation is resumable | Reattach with preserved operation/session identity and current observer epoch |
| Confirmed suspended/quiescent, with resumable state | Retain that visit for explicit resume |
| Unknown or contradictory | Report reconciliation required; no blind retry, new session, or fabricated completion |

On restart, acquire local ownership and validate the store before calling inspection ports. Suppress normal dispatch while unfinished intents are reconciled. This permits automatic inspection to resolve known states; it does not mandate human intervention when inspection suffices.

Fakes must maintain operation evidence outside the controller object's lifetime so tests cover a crash between adapter start and receipt persistence. A not-found response counts as never-started proof only when the fake's durable evidence contract explicitly guarantees it. Production command reattachment, Pi reconnection, and genuine external idempotency are future integration questions, not simulated guarantees attributed to those systems.

### 6. Transactional local storage

Propose SQLite via a Rust-1.96-compatible `rusqlite` release, using a bundled SQLite build, transactions, foreign keys, WAL, and full synchronous commits. Record the native build-tool requirement when pinning the dependency. Tokio is also a proposed compatible dependency. Verify the exact released APIs and MSRV before relying on them.

The library receives an explicit state root, project identity, and environment identity. There is no implicit run-store creation during validation. Use an opaque generated run-directory component rather than joining arbitrary proposal/task strings into filesystem paths. A proposed layout is `<state-root>/<generated-run-id>/run.sqlite3` plus a writer lock and SQLite sidecars. Treat the directory as private, and document that it must not be committed or copied as a portable session bundle.

Store:
- Format metadata, frozen factory bytes/fingerprint, selected workflow, run/project/environment identities.
- Current frontier, active visits, questions, round state, session references, counters, accumulated duration, and expiry latch.
- Attributable visit/receipt history and sequenced transition records, with once-only constraints and revision checks.

Keep completed visit history in records rather than duplicating an ever-growing full history in every transition payload. Inspection can page history while identifying its committed revision. Validate loaded identities, graph references, counters, and round relationships rather than merely deserializing a JSON value. Fingerprints detect inconsistent snapshots, not malicious tampering or authorization failures. Reject unsupported path encodings explicitly rather than making lossy identity keys.

Hold an OS-backed advisory writer lock for the controller lifetime; database transactions alone do not protect work between commits. Increment a writer epoch when a new controller takes over. Run-store revision checks reject stale writes. Readers take a consistent database snapshot without acquiring execution ownership. This is same-environment local protection only, not a distributed proposal claim.

Alternatives: a single rewritten JSON file lacks an atomic multi-record receipt/counter history contract; a bespoke append log needs its own framing, torn-write recovery, and indexing. SQLite adds build/storage machinery but avoids inventing those guarantees. No database daemon is introduced.

### 7. Clock policy and checkpoint precision

Use a supplied monotonic clock while the controller is alive, never a saved process-local instant or wall-clock subtraction across restart. Persist accumulated duration in a checked, portable representation. Wall timestamps may aid diagnostics but do not determine consumed runtime.

| Condition | Runtime treatment |
| --- | --- |
| Ready structural work, nonhuman operation, dispatch/context wait, or outstanding cancellation/reconciliation | Charge elapsed workflow time once |
| Only human questions remain and `count_human_wait` is false | Exclude |
| Only human questions remain and `count_human_wait` is true | Charge once |
| One human waits while another branch works | Charge once, not per branch |
| Administrative pause has committed after confirmed quiescence | Exclude |
| ADM's run controller is not running | Exclude downtime; do not infer work from wall time |
| Run has completed | Stop accounting |

Accounting starts after run validation and writer acquisition when the controller begins execution or reconciliation. At state boundaries, first account for the preceding interval using its prior clock mode, then persist the new mode and accumulated duration. Periodic checkpoints and deadline checks prevent a long operation from depending on completion to notice expiry. Propose a 100 ms host checkpoint cadence; this is a cooperative accounting/checking interval, not a hard kill deadline.

An administrative pause becomes effective only at the committed quiescent pause boundary. Cancellation delay remains chargeable. If cancellation times out or its state is unknown, report stopping/reconciliation required rather than stopped; a forced controller exit is unclean and must not be called a graceful pause.

Clean shutdown checkpoints consumed time. After an unclean crash, only committed consumed time is authoritative; the unmeasured interval between the last checkpoint and process death cannot be reconstructed exactly while also excluding unknown downtime. Expose that uncertainty on inspection and continue from the checkpoint rather than inventing wall-time execution. Under healthy operation checkpoints constrain the normal gap; arbitrary storage stalls or process death are not exact crash-time accounting. This limitation must be documented and failure-tested, not hidden as a precision guarantee.

### 8. Expiry, stop barriers, and terminal races

A runtime expiry transaction latches exhaustion and disables normal dispatch before cancellation. Outstanding rounds retain their completed facts but are marked abandoned for normal continuation. Start the optional validated handler only after unfinished operations are confirmed quiescent; it executes as an exceptional root continuation, not as an unlaunched branch or join. Late old-round events cannot restore normal control flow.

The same exhausted duration is not rearmed: handler execution may proceed through declared routes without immediately retriggering the spent budget. Continue reporting consumed duration and the exhaustion latch. This does not grant a fresh allowance or imply a hard maximum on handler work; authors can route the handler to human input or a terminal. A separate handler timeout is not introduced.

Administrative pause/shutdown holds still block dispatch, including handler dispatch. If expiry occurs while an administrative stop is pending, persist both facts; after quiescence remain held, then enter the pending handler only after an explicit resume. If no handler exists, retain the exhausted pause without resetting the budget. On a simultaneous terminal and expiry, the first committed transition determines which path is active; committed completion cannot be overturned by a later timer event.

Keep stop requests responsive while waiting for adapters. Use a finite host cancellation grace period, proposed as 30 seconds. Its expiry reports unresolved operations; it does not manufacture quiescence. A coordinator cannot undo already performed external effects.

### 9. Verification and review surface

Add runner/state tests with virtual time and failure points at intent creation, adapter start, receipt commit, successor release, round release, pause commit, and handler activation. Include independent-branch progress, nested loops/joins, cross-task context/session isolation, duplicate/foreign receipts, cap races, pending human questions, writer contention, and same-environment restarts.

Keep the archived first-slice coverage checklist unchanged in scope. Add a runner-specific scenario-to-test checklist that works from active or archived deltas. Existing CLI side-effect sentinels must still pass after adding Tokio and storage dependencies. Integration tests may spawn test helpers for OS-lock/crash tests; the runner itself must not spawn declared commands or real harnesses.

The principal review choices are the library-only first slice, SQLite and its build dependency, branch-local task/session policy, run-wide suspension on unhandled pathway exhaustion, once-only runtime-handler semantics, and explicit crash-tail accounting uncertainty. The two high-level timer policies are confirmed; these detailed choices remain part of this proposal's review, not additional prior agreements.

## Risks / Trade-offs

- [Persisted intent is mistaken for exactly-once execution] → Reconcile operation evidence and block on unknown state; never promise external effects are atomic with the database.
- [Cancellation failure is reported as a safe pause] → Use stopping/reconciliation-required phases and do not launch a runtime handler before quiescence.
- [A crash loses uncommitted clock observations] → Checkpoint periodically, preserve consumed duration, and disclose the unmeasured tail without charging downtime.
- [SQLite or disk failure prevents durable acknowledgement] → Stop new dispatch, attempt suspension, report the last committed revision, and recover before further progress.
- [Copied local state is mistaken for environment portability or distributed ownership] → Require matching supplied identities, enforce local locks, and defer Beads claims and portable recovery.
- [Session reuse leaks across concurrent branches] → Scope reuse by task, agent, and stable branch lineage; recovery preserves the original visit's handle.
- [Fake ports conceal integration limits] → Keep production adapters and CLI execution absent; document which evidence future adapters must actually supply.
- [Run history and captured skill bytes consume storage] → Store the factory once, retain paged history, bound channel/in-flight resources, and defer destructive retention rather than silently deleting recovery evidence.

## Migration Plan

1. Add the library modules and compatible pinned dependencies behind explicit construction; preserve the existing CLI and definition formats.
2. Introduce local state format version 1; there are no earlier run stores to migrate. Reject unknown versions instead of auto-repairing them.
3. Verify existing definition tests and all new execution/recovery scenarios before considering real integration. Update the roadmap's status only after verified delivery.
4. Rollback consists of stopping fake-driven controllers and retaining or explicitly removing their test/private state. Do not delete run evidence automatically or rewrite frozen definitions.

No production rollout or automatic pickup is enabled by this change. Implementation begins only after the proposal is reviewed and the user separately requests apply.
