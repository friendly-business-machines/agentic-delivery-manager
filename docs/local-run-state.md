# Local run state

The store and coordinator pass fake-driven graph, clock, stop, same-environment
recovery, and integrated acceptance tests. The [change is archived](../openspec/changes/archive/2026-12-12-add-delivery-runner/)
after verification and stop/recovery corrections. There is no production delivery CLI.
The separately constructed [live adapter library](execution-adapters.md) requires
explicit preparation and scope authority; opening this store does not enable it.

## Explicit construction and private layout

`run_store::RunStore::create(state_root, frozen_run)` creates one private run store.
The caller supplies a state root and run/proposal/project/environment identities.
It is never called by `adm factory validate`. Original definitions are loaded before
creating a `FrozenRun`; opening an existing store never reevaluates Python.

The directory name is a SHA-256 encoding of the exact run ID, not a proposal/task
path or a lossy filesystem label. An existing directory is refused, never overwritten.
State-root paths must be valid UTF-8. Run directories, database files, locks, and
existing SQLite sidecars cannot be symlinks or special files. New Unix run directories
are mode 0700 and new database/lock files mode 0600. Protect the state root itself;
these checks are not an OS sandbox against hostile concurrent filesystem mutation.

```text
<explicit-state-root>/<encoded-run-id>/
  writer.lock
  run.sqlite3
  run.sqlite3-wal    # SQLite-managed while WAL is active
  run.sqlite3-shm    # SQLite-managed shared-memory sidecar
```

Do not commit this directory, publish its contents, or copy only `run.sqlite3` while
it is live. It contains captured prompts/skill bytes and private execution metadata.
Possession of a copied database does not establish the current environment or Beads
ownership. Supplied project/environment IDs are a trusted caller contract, not a
hardware attestation or authorization mechanism.

Building bundled SQLite requires native C build tools; see
[runner build requirements](delivery-runner.md#build-boundary).

## Atomic records and compatibility

Run-store format 2 records a frozen factory/fingerprint, selected workflow,
identities, current frontier, active visits/questions/rounds, counters, session
references, runtime checkpoints/effective clock mode, writer epoch, and revision.
Finished visits and round/question records have separate ledger rows; a transition
does not rewrite all prior visit history. The frozen factory record itself retains
format version 1. `RunView::store_version` reports the enclosing store version.

Legacy run-store format 1 remains strictly readable but cannot represent the new
explicit command-signal termination. New writable stores use format 2. Opening a
legacy run for execution refuses until `RunStore::migrate(root, run, project,
environment).await` is explicitly requested under exclusive local writer ownership.
Migration atomically updates format metadata without changing frozen bytes, progress,
receipts, counters, questions, sessions or runtime. It does not acquire a new
execution epoch, start delivery, or create an adapter journal. Read-only inspection
never migrates. Unsupported/corrupt input and project/environment mismatches fail
closed. Lost migration acknowledgement requires inspection: the commit may already
be durable. Retrying a completed migration is idempotent.

Older software rejects format 2 rather than interpreting it as format 1. There is
no automatic downgrade. Restoring a pre-migration copy is safe only when it cannot
discard later progress or external effects; otherwise retain the compatible reader
and obtain an explicit recovery plan. See the genuine committed-v1 fixture and
migration fault tests in `tests/store_migration.rs`.

SQLite uses WAL, full synchronous commits, and a capacity-one command queue to an
owned native storage thread per writer. A lifetime-long worker does not occupy Tokio's
finite blocking pool, leaving it available for inspection/other blocking work; callers
must still bound the number of open stores. Dispatch intent and accepted transitions must commit before the coordinator
can acknowledge them or release successor work. Receipt evidence, cursor/counter
changes, runtime checkpoint, and revision are one transaction. Once a receipt is
complete its immutable evidence cannot be overwritten. Scoped counter rows are
validated instead of using tuple-keyed JSON objects.

Unknown versions, wrong fingerprints, duplicate JSON keys, inconsistent graph or
ledger references, regressing counters/identities, stale revisions, and nonprivate
or unsupported paths fail closed. The store never repairs them by creating an empty
run. A failed initial creation may leave a private incomplete directory; it is an
error, not a successfully created run. Do not erase recovery evidence automatically.

Fingerprints establish consistency, not protection against a user deliberately
rewriting both data and fingerprint. Integrity checking is not distributed fencing.

## Independent adapter evidence

Explicit live preparation can create a separate private `adapter.sqlite3` and
`adapter-writer.lock` in the existing run directory; ordinary fake use and run
inspection do not create them. Journal format 1 is independent of run-store format
2. Registration is permitted only before operation progress and binds the frozen
fingerprint, run/project/environment, registration epoch and finite record limits.
Reopening missing, corrupt or incompatible expected evidence fails; it never creates
an empty replacement journal or silently switches unfinished fake work to live work.

Journal records retain immutable request/launch digests, native session/process/scope
identities, pre-effect admission, completion proofs and unacknowledged receipts.
A matching generation matters: a recycled PID is not the original process. Durable
`Running` or `Admitting` is historical evidence, not proof of the native operation's
current status; independent inspection is still required. An intact registration
and complete ledger can establish unstarted intent; missing/deleted evidence cannot.

Pi operation records additionally retain the owned session plan, predecessor lease,
filesystem generation witnesses, prior sealed history prefix and any quiescent
checkpoint. The indexed session chain must match the original task/agent/lineage,
launch authority and committed ADM session; a later holder cannot overlap unresolved
work or reuse an unsealed conversation. File creation follows durable reservation,
and readiness follows exclusive private materialization. Lost readiness acknowledgement
is inspected, never repaired over an orphan. A native session file or its history
checkpoint is not a completion receipt, never clears an effective pause, and never
authorizes blind prompt replay. Ordinary operation rows retain record version 1;
explicit Pi continuation uses record version 2 with at most 32 separately admitted
attempts, each preserving its predecessor stop proof, sealed history and input.
Old strict readers reject that variant rather than reinterpret it. The native
session stays fixed while child/pipe generations change only after the predecessor
is retired. Exact accepted input must survive in the restored branch; a header or
unrelated branch is insufficient. Lost continuation acceptance remains unknown,
including after reopen. Controller handoff claims existing immutable records and
binds generation-affine controls before deferral; it does not create a continuation.

The runner's intent and the adapter journal are separate transactions, not a
distributed commit. A launch marker without native acceptance is uncertain. Native
completion is journaled before delivery and remains replayable until durable runner
acknowledgement; a queued event or lost/negative acknowledgement does not prune it.
Completion proof must identify the native request/termination and matching quiescent
scope. Acknowledgement is accepted only against a matching committed runner receipt.
Faults between native completion, runner commit and journal acknowledgement can
therefore replay an exact receipt without consuming a route twice.

Per-operation revisions prevent an older inspection snapshot from replacing newer
stop authority. Native/scope stop proof records quiescence separately from
resumability; only joint positive continuation proof permits continuation. A
controller epoch claim does not reopen admission. An authoritative `NeverAdmitted`
scope plus matching native NeverStarted evidence can establish `ProvenUnstarted`,
not merely an idle/absent process. A subsequent authorized attempt requires a new
scope generation, retains the prior proof (at most 32 prior attempts), and keeps the
same immutable operation/visit/context. Missing rows or an ambiguous admission marker
do not supply this proof. Local admission tickets are permanently fenced on stop;
a delayed old future cannot reuse a newly authorized attempt's permission.

Journal defaults bound retained operations to 100,000 and each operation record to
1 MiB; the writer queue has capacity one and an owned native thread. There is no
retention API that evicts unresolved operations or unacknowledged receipts. Reaching
a bound stops admission rather than deleting authoritative evidence. Bound the
number of open journals as well as stores. Closing a journal waits for SQLite/lock
teardown, not backend quiescence. These records contain private task/native identity
data; credential **values** do not belong in launch bindings. Do not publish journals,
copy live SQLite files without a consistent backup, replace one store from an older
backup independently of the other, or treat copied files as portable execution proof.

## Writer ownership and inspection

The writer holds an OS-backed advisory file lock across database transactions and
adapter work. A second writer is refused; an OS process exit releases the lock.
A replacement writer increments the durable epoch. Old epoch/revision updates fail.
This protects one run in one selected local state root only. It is not a global lock
on a proposal and does not replace future Beads ownership/expiry/reclaim.

`RunStore::inspect(root, run)` opens a consistent read-only run view without acquiring
execution ownership, calling adapters, or advancing work. `RunStore::history` pages
visit records (1–1000 per page), requiring the inspected revision; a changed revision
requires inspecting again rather than mixing pages. Open-time integrity validation
checks retained history as well as the active projection, so large histories have a
validation cost even when response pages are bounded.

Call `store.close().await` before a controlled same-process reopen. It waits for the
blocking worker to close SQLite and release the file lock. Simply dropping the handle
requests cleanup but does not synchronously wait for the worker to finish.
`store.closed()` supplies a cloneable observer that can await worker teardown after
ownership moves into a controller or that controller is aborted. This signal proves
local lock release, **not** backend quiescence or a successfully completed pause.

## Runtime checkpoints

Stored time is consumed monotonic duration with subsecond precision, exhausted/handler
latches, captured handler context, effective clock-pause mode, and an uncertainty flag.
No process-clock origin, live timer, or interpreter continuation is persisted. Effective
pause mode survives a temporary reconciliation phase; rechecking an administratively
paused job does not spend its remaining allowance. Explicit resume re-enables accounting.

A clean checkpoint is acknowledged only after quiescence. `clean_checkpoint=false`
means the last stored view cannot establish a clean stop. Read-only inspection exposes
this and `RunView::checkpoint_uncertainty()` without inferring crash time from wall time.
Opening an unclean run latches `runtime.unmeasured_tail`; the known consumed duration
remains unchanged. The flag is not cleared by a later clean pause/completion.

Nine consumed seconds of ten leave one chargeable second after restart, regardless of
10,000 seconds offline or a delayed paused-state recheck. See the controlled traces in
[clock modes](delivery-runner.md#clock-modes-and-effective-stops). Cooperative sampling
and persistence latency still apply; the checkpoint is not an exact crash-time meter.

## Failure and restart boundary

`FailureInjector` and `CommitFault` exist for fake-driven tests. A before/during fault
leaves the previous transaction authoritative. An after-commit fault simulates a
lost acknowledgement: durable state may be newer than the caller's view. Stop normal
advancement and reopen/inspect before continuing; do not reuse the stale in-memory
snapshot or fabricate a success acknowledgement.

The store preserves pending intents and frozen definitions across source edits or
deletion. Opening requires matching supplied project/environment identities. Opening
a database alone does not prove whether an operation ran or is safe to retry.

### Evidence-based reconciliation

A new controller establishes a writer epoch and reconciles **all** unfinished operations
before releasing normal successors. An independently retained `FakeExecutor` service
supports the following evidence table; it is not a promise that every future adapter
can establish the same facts.

| Evidence | Action |
| --- | --- |
| Proven completed | Commit the original visit's receipt once; do not execute it again. During a hold/recovery barrier, retain it without advancing successors yet. |
| Running or suspended and resumable | Reattach the original operation/visit/context/session under the current observer epoch, not a fresh command or session. During stopping, suspend/inspect instead of resuming it. |
| Authoritative never started | If persisted start evidence does not contradict it and normal work is permitted, dispatch the **original** intent identity. This is not a retry of an executed command. |
| Unknown, lost evidence, transport error, or contradiction | Record `ReconciliationRequired`, block normal dispatch, and attempt suspension of other known work. Absence in a replacement empty service is not proof of never-started. |

Explicit `Control::Reconcile` retries inspection, not the business command. Restored
questions, task bindings, partial nested round arrivals, sessions, capped counters, and
runtime-handler progress retain their identities. Completed runs stay complete.
A known completion in one branch cannot bypass another branch's unresolved evidence.

An obsolete observer cannot complete an active visit. An exact receipt already committed
in retained history may be acknowledged as a duplicate even after an epoch change;
that acknowledgement cannot take another route or spend another traversal. Future
adapters must correlate durable intent IDs and retain usable evidence when acknowledgements
are lost. This guarantees exactly-once **transition application**, not exactly-once external
effects, portable sessions, distributed ownership, or safe blind command retries.

### Verified failure/restart traces

`FailureInjector::next_commit` or `next_transition` inject one before/during/after-commit
fault. The latter targets a coordinator transition kind without racing an unrelated
checkpoint. These are explicit testing controls, not repository workflow permissions.

- Intent failure never releases a fake start, including a committed intent with a lost
  acknowledgement. Reopen either creates the still-uncommitted intent or inspects and
  dispatches its already-committed identity (`failed_intent_commit_never_releases_an_adapter_start`).
- Receipt failure never acknowledges durability or releases a successor from volatile state.
  Reopen consults SQLite and service evidence: the original result/counter transition apply
  once, whether the previous transaction rolled back or its acknowledgement was lost
  (`receipt_commit_failures_never_acknowledge_or_release_successors_before_recovery`).
- A failed quiescent checkpoint does not acknowledge a durable pause even when the backend
  is already suspended. The after-commit case may have a real paused checkpoint newer than
  the controller's last confirmed view; reopen resolves that ambiguity
  (`failed_quiescent_checkpoint_never_reports_a_durable_pause_and_reopen_uses_sqlite_truth`).
- A receipt can commit successfully before a later terminal-step commit fails. That receipt
  acknowledgement is valid but does not claim workflow completion. Reopen commits the terminal
  once or observes its already-committed result, without rerunning the operation
  (`terminal_commit_failures_do_not_claim_completion_or_rerun_the_finished_operation`).

All these paths stop normal advancement and attempt best-effort suspension after storage
results become unconfirmed. This preempts even a stalled stop-inspection client after
an earlier suspension request, allowing an independent best-effort suspension attempt.
A blocked read-only inspector must never prevent that attempt. Never erase evidence or reset state to make an ambiguous run
appear fresh. The tests retain the same fake service across controller replacement;
losing that service is separately tested as unknown state, not successful recovery.

### Stop/reconciliation interleavings

Verification found and corrected two interleaving defects. These are additional tests
of the existing contracts, not new workflow fields or state-format changes:

- A pending inspection is canceled/superseded when a stop requires suspension. Cached
  suspended visits still being reconciled receive fresh quiescence checks. Client
  cancellation alone never completes a pause; stop inspectors can finish and supply
  real evidence. Tests cover pause, shutdown, runtime expiry/handler ordering, and
  storage failure with both recovery and stop inspectors blocked.
- Recovery retains an effective automatic pause independently of `Reconciling` phase
  checkpoints. A cap-paused run with no administrative hold can crash repeatedly
  during inspection without reattaching its suspended sibling. Its counter, round,
  visit/session, and allocator identities remain unchanged. Reconciliation requested
  during an automatic cap stop also cannot authorize resumption.

Concrete regression names are in the [scenario checklist](runner-scenario-coverage.md).

See [runner scenario coverage](runner-scenario-coverage.md) for the implemented
storage checks, including real process-death locking and transactional fault tests.
