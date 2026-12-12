# Proposal

## Why

ADM can validate and freeze workflow definitions, but it cannot advance a run or restore progress after interruption. A tested execution-state contract is needed before live harnesses, Beads ownership, and repository operations can safely attach to the graph.

## What Changes

- Add a Rust/Tokio runner library over the existing validated graph, with explicit run, proposal, task, node-visit, branch, and parallel-round identities. Python remains definition-only.
- Execute prescribed routes, loops, nested forks/joins, pending human choices, terminal results, and scoped traversal caps using fake execution adapters and supplied coordination inputs.
- Add a transactional local run store containing the frozen factory, execution progress, receipts, counters, pending questions, session references, and accumulated runtime. Dispatch intent must be durable before an adapter is called.
- Support local single-writer protection, read-only inspection, graceful pause/shutdown, and same-environment restart. Reconcile unfinished operations before advancing; never blindly repeat commands or claim exactly-once external effects.
- Implement the confirmed timer policy: exclude administrative pauses and ADM downtime; exclude human-only waiting by default, but continue counting while a sibling performs nonhuman work. Count elapsed workflow time once, not per branch.
- Persist runtime-limit exhaustion and coordinate cancellation before its optional exceptional handler starts. Retain completed branch facts and prevent late results from advancing superseded work.
- Prove these contracts with fake adapters, controlled time, transactional failure injection, and restart tests. Document the product sequence in `docs/roadmap.md`.

This is a library and test-harness slice, not a production delivery command. No live Pi or other harness, actual command execution, interactive human frontend, Beads selection/claims, worktree manager, configuration replacement, TUI, or background service is introduced. The existing validation CLI stays offline and side-effect-free.

## Capabilities

### New Capabilities

- `delivery-execution`: Advance frozen workflows with explicit execution identities, structured concurrency, supplied task contexts, waiting states, scoped limits, clock accounting, and coordinated suspension through an adapter boundary.
- `local-run-state`: Persist and inspect consistent run state, protect a local writer, preserve configuration and operation identities, and reconcile interrupted work on same-environment restart.

### Modified Capabilities

None. `workflow-definition` owns the existing graph contract; this change consumes it rather than altering Python builders or graph fields. `factory-configuration` continues to describe side-effect-free loading and validation.

## Impact

- Adds runner, adapter-port, clock, and local-store modules to the Rust library; extends the pure decision helpers with explicit counter snapshot/restore support without changing their routing semantics.
- Proposes compatible Tokio and transactional embedded-storage dependencies, with their versions, build requirements, and exact APIs checked during implementation against Rust 1.96.
- Adds execution/state documentation and scenario coverage separate from the archived first-slice checklist.
- Creates a foundation for later adapters and coordination, but does not establish Beads ownership, Git isolation, production readiness, or cross-environment session restoration.

The detailed storage choice, API shapes, and state-machine boundaries in `design.md` are proposals for review, not decisions already attributed to the user. Implementation requires a subsequent apply request.
