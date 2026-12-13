# Approved rebase integration follow-up

## Scope and authorization

The user approved rebasing `feat/issue-tracker-integration` onto `main`, resolving
integration conflicts, running combined verification, and fast-forwarding `main`
only after verification. Do not push. `backup/issue-tracker-pre-rebase` preserves
original commit `a97c290`; the target main commit is `1712da6`.

After a policy conflict was surfaced, the user approved retaining main's existing
explicit-migration policy. This supersedes the issue change's earlier promise of
migration-free execution of version-1 stores; the original archived artifacts and
verification describe their historical pre-integration behavior.

## Requirements and scenarios

- Preserve both issue operations and Pi/command/human execution; do not choose one
  implementation over the other or add implicit live registry/harness tools.
  Scenario: all existing provider and execution-adapter suites remain passing.
- Separate frozen factory/header versions from the enclosing run-store version.
  New writable stores use current store format 2, with issue tables required only
  for issue-capable frozen headers. Schema-1 factories remain valid.
  Scenario: fresh version-1 and version-2 factory runs both execute on store v2;
  signal completions coexist with durable issue receipts.
- Preserve version-1 read-only inspection and exact frozen bytes/fingerprints.
  Execution requires the existing explicit, exclusive, atomic migration first.
  Migration does not dispatch work, change the frozen factory, or create tracker
  operations/adapter evidence. No automatic migration or deletion/recreation.
  Scenario: genuine legacy fixtures inspect without writes, refuse execution before
  migration, and resume after explicit migration without repeating completed work.
- Preserve epoch/generation-affine execution controls through issue/delegate mux
  composition. Do not defer delegated admission/control construction past await.
  Scenario: issue and agent/command mixed fake execution retains capacity, recovery,
  cancellation, and terminal-result behavior under the current ExecutionPort API.
- Preserve both main-spec scenario sets and update only the approved conflicting
  compatibility policy; existing archives remain provenance, not silently rewritten
  claims about the new combined implementation.

## Design

Keep main's `CURRENT_STORE_VERSION`, signal-completion variant, explicit migration,
store-version checks and owned epoch-aware controls. Keep issue request/result/file
journals, versioned frozen factory wires, direct issue dispatch and explicit mux.
Use independent store/header validation rather than requiring equal numbers.
An issue-capable header in a legacy store is invalid; ordinary header-v1 stores
need no issue tables even when the enclosing store is format 2.

## Tasks

- [x] Resolve dependency, core type/port/store, specification, and documentation conflicts while preserving both features and the approved migration policy.
- [x] Adapt issue mux, fake/test executors and live preparation boundaries to the current execution-control contract; add focused combined-store/composition regression evidence.
- [x] Reconcile legacy fixture tests and user guides with explicit migration, preserving frozen data and historical verification provenance.
- [x] Run formatting, strict Clippy, full tests/doctests/all-targets, both factory validators, inert/fake examples, main-spec validation, and archive-safe coverage checks; record results.

## Verification results

- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`: passed.
- `cargo test`: **658 passed including doctests**; `cargo test --all-targets`: passed.
- `cargo run --example issue-runner`: fake-only completion/reconciliation passed.
- `cargo run --example explicit_live_preparation`: inert default passed; no live
  credentials, provider smoke, or production deployment certification requested.
- Both factory validators passed with unchanged fingerprints:
  - proposal: `f07b2230a491c84e47cec233b64dfe8e43ca18711d41cb2c504fa5592f54b9d8`
  - issue: `727e8c3a01ec9b9164f67b01b3224b3ee36c89018bb3a983aa40b9f78e5f6927`
- Strict validation of all **seven** main specs and diff checks passed. An inventory
  comparison against main and the backup confirmed that neither branch lost any
  main-spec requirement or named scenario.
- `tests/issue_execution_integration.rs` proves synchronous delegated admission,
  owned generation-affine control capture, and signal completions plus issue
  receipts in one store across reopen without repeated work.
- `tests/issue_dispatch.rs` additionally proves consuming issue dispatches cannot
  be serialized into native adapter journals or reconstructed from JSON.
- Genuine issue legacy fixtures now test refusal before explicit migration,
  unchanged read-only inspection/frozen bytes, migration without progress change,
  and resume without repeating completed work. Existing migration fault/signal
  tests also pass. No user run data was migrated or deleted.
- Logs: `/tmp/adm-rebase-final-tests.log`,
  `/tmp/adm-rebase-final-all-targets.log`, `/tmp/adm-rebase-composition.log`.

## Authorized final Git operations

After recording this validated tree, complete the rebase, confirm its worktree is
clean, and fast-forward a clean main only if it still points to approved target
`1712da6`. The backup remains at `a97c290`. Verify the resulting branch ancestry
and clean worktrees afterward. Do not push. These Git results are reported after
commit creation rather than embedding a self-referential commit hash in this note.
