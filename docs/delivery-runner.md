# Delivery runner library

Implemented and acceptance-tested in [add-delivery-runner](https://github.com/friendly-business-machines/agentic-delivery-manager/tree/main/openspec/changes/archive/2026-12-12-add-delivery-runner/),
archived after verification and correction of its stop/recovery findings. There is no
`adm run` command and no production harness, command, or interactive human adapter.
Factory validation does not construct a runner or open a run database.

Version-2 [issue nodes](issue-tracker-operations.md) now dispatch through explicitly
composed direct Rust adapters for all six providers. The
[library walkthrough](issue-runner-library.md) explains `IssueExecutionMux`,
credentials, bindings, workspaces, and optional existing delegates. Shared fake
conformance and integrated recovery checks pass; see
[verification boundaries](issue-verification.md). This does not create a live
harness adapter or configure user tools/MCP/permissions.

## Build boundary

The runner pins Tokio 1.48.0 and rusqlite 0.37.0. SQLite is bundled: building
requires a native C compiler and archiver in addition to Rust 1.96. No installed
SQLite server, Python, Pi, Beads, or model credentials are needed. SQLite's bundled
native build does not introduce a global allocator or an evaluation subprocess.

`runner_compatibility::bundled_sqlite_transactions_run_off_the_async_scheduler`
checks the actual pinned APIs, WAL/full synchronous storage, committed transactions,
rollback, a second connection, and a blocking worker outside async scheduling.

## Execution records

`runner::records` defines distinct run, proposal, task, token, visit, operation,
question, round, and session IDs. IDs preserve their UTF-8 spelling and reject
blank values or more than 256 bytes. Generated internal IDs use a checked monotonic
sequence; they are never graph node names or inferred Beads IDs.

`FrozenRun::new` takes an already resolved factory, selected workflow, and explicit
run/proposal/project/environment identities. It validates the fingerprint and
normalized Rust graph without running Python. `RunState::initial` constructs the
frontier; `RunState::validate` checks references before persisted state can be used.
These records contain no interpreter continuations, adapter objects, or live clocks.
The [transactional store](local-run-state.md) and graph coordinator are implemented.
Graph, clock, stop, same-environment recovery, and integrated six-boundary trace tests
pass; all 55 delta scenarios have executable test references.

`TraversalCounts::records` exports explicit serializable rows. `restore` validates
known capped routes, effective scopes, positive counts within allowance, and unique
keys. It does not reset or merge duplicate records. Existing pure decision behavior
is unchanged.

## Fake service contracts

`runner::ports` supplies `ExecutionPort`, `ContextPort`, `Clock`, typed controls,
and attributable completion observations. `RequestKind` represents inert agent or
command requests. Agent request skills are explicit captured bundles, not ambient
skill discovery. Simulated choices identify a run, question, and visit.

`FakeExecutor` is an in-memory service shared through clones, independently of a
controller's lifetime. Starting the same operation twice is rejected. Inspection,
reattachment, suspension, delayed cancellation, and completion use the original
operation identity. Completion evidence survives a disconnected event channel.

An empty fake service is **not** proof that an old command never ran. Tests can
explicitly `register_run` to grant that service an authoritative run ledger; only
then can absence mean `NeverStarted`. Replacing the service and losing its evidence
returns `Unknown`, not an automatic retry. This is a fake protocol contract, not a
claim about any future Pi or process adapter.

`FakeContexts::bind` scripts task bindings by node and branch lineage, retaining
inherited context when no override exists. `ManualClock::advance` explicitly moves
time; `MonotonicClock` measures elapsed Tokio monotonic time. Nothing reads process
downtime from wall time.

## Coordinator API and durable acknowledgements

`Runner::spawn` consumes an owned `RunStore`, injected execution/context/clock ports,
and positive `Options`, returning a control `Handle` and a Tokio join handle. It does
not initialize a TUI, background service, subprocess, or production adapter.

```rust,ignore
let (handle, task) = Runner::spawn(
    store, Arc::new(fake_executor), Arc::new(fake_contexts),
    Arc::new(manual_clock), Options::default(),
)?;
```

The fixture setup in `tests/runner_execution.rs` exercises this exact API. Wait for
`handle.status().ready`, and check `problem`, before relying on initialization or
requesting resume. `Status.view` is the last confirmed durable snapshot; its stored
phase alone does not mean restored operations have already been reconciled by this
controller. `Handle::changed` asynchronously observes status changes.

The coordinator serializes state transitions while independent fake operations run
concurrently. Positive in-flight limits, bounded event/control queues, and bounded
structural batches keep completion/stop processing available. A persisted scheduling
cursor rotates ready tokens so a looping branch does not starve a sibling when
capacity is one. A restored controller rejects a capacity smaller than its preserved
outstanding operation set rather than silently exceeding that bound.

`DispatchRequest` is released only after its intent transaction succeeds. A completion
`Delivery` has a separate acknowledgement channel: sending it into a queue is **not**
a durable acknowledgement. The coordinator sends `ReceiptAck` only after committing
the receipt/transition or confirming an exact already-committed duplicate. Fakes retain
evidence when acknowledgement is lost. Conflicting outcomes, foreign visits, and
obsolete observer epochs cannot advance another visit.

## Contexts, sessions, and parallel rounds

The supplied nonblocking context provider explicitly resolves each new task activation.
Missing context leaves that token waiting, without a fake start or a guessed issue ID.
Bindings become immutable on dispatch. Fork children inherit candidates but can receive
different task bindings; their suspended parent resumes with its own context at join.
This is a Rust coordination seam, not a Python output-binding expression.

Each fork visit creates a new round and records every child before dispatch. Nested
rounds retain ancestry. Arrivals are durable; the continuation releases once after
all current-round branches arrive. Rework revisits create new visits and rounds.
Old receipts cannot satisfy new rounds, and sources cannot invent a new branch edge.

Agent requests contain exactly their selected skills and share immutable bundle bytes.
Fresh sessions differ on new visits. `reuse_task` uses run/task/agent/stable branch
lineage, preserving sequential reuse without concurrent siblings or unrelated agents
sharing a mutable session. Reattaching an unfinished visit preserves its own session;
it is not a new fresh-policy visit.

## Human input and pathway caps

A human activation creates a stable question without using stdin or an execution slot.
`Control::Choice(HumanChoice { run, question, visit, choice })` must identify the current
question and a declared choice. Missing input stays pending. Completed siblings remain
recorded while a question waits. A choice accepted during an administrative hold is
persisted but does not dispatch successors until resume. Choices for obsolete questions
are rejected; they cannot answer a later visit's question.

A cap counts taking one configured route, not entering its destination. A three-traversal
rework allowance permits the initial visit plus three rework returns; the fourth return
is denied, including after restart. Task scope keeps separate allowances, proposal scope
shares one across that proposal's tasks. An unhandled exhausted route suspends the run;
resume does not reset or bypass it. A configured handler is a normal contained transition
without consuming the denied traversal or resetting the counter.

## Clock modes and effective stops

Consumed time is a checked `Duration`, not a saved `Instant` or wall-clock origin.
The controller establishes a new monotonic baseline on restart. Its persisted effective
clock-pause mode remains paused while a replacement controller rechecks suspended work;
reconciliation is not an implicit resume. This also preserves automatic cap pauses
across repeated crashes during reconciliation, even without an administrative hold.
Blocked routes and effective clock-pause mode remain authoritative through temporary
phases; only a permitted explicit resume enables reattachment of paused work.
A newly observed running/unknown operation
invalidates that pause assumption, discloses uncertainty, and blocks normal work until
reconciled/quiescent.

Administrative pauses and ADM downtime are excluded. Human-only pending questions are
excluded unless `count_human_wait=True`; a human question alongside active nonhuman work
is chargeable. Count elapsed workflow time once, never sum sibling durations. Missing
nonhuman task context and normal automated scheduling are not human-only waiting.

A pause first stops new scheduling and requests suspension once per known operation.
Stalled recovery inspection clients are preempted so they cannot block that request.
Aborting an inspector proves nothing about the backend: suspended evidence must still
arrive under the original operation identity. Subsequent stop inspections are allowed
to complete rather than repeatedly aborted; repeatedly sending a stop request is not proof. Cancellation delay stays chargeable until the quiescent checkpoint.
Only then does `Pause` acknowledge success and preserve the current visits/round arrivals.
Grace expiry reports `ReconciliationRequired`, never a fabricated successful pause.
Later proof may establish quiescence. A new explicit pause/reconciliation attempt has a
fresh finite cancellation grace, not a reset workflow budget or a command retry.

`shutdown` closes the control endpoint immediately and rejects queued requests instead
of leaving their acknowledgements indefinitely pending. Adapter deliveries are still
processed during stopping. The shutdown acknowledgement follows the final durable
checkpoint **and** SQLite/writer-lock release; unresolved shutdown returns an error.

Timing is cooperative: default observation/checkpoint cadence is 100 ms, with scheduling,
storage, and cancellation latency. It is not a hard real-time kill deadline. Implementation
`Options` default to 32 in-flight operations, 256 entries per queue, 128 structural steps
per batch, and 30 seconds cancellation grace. Bounds must be positive and representable
by Tokio channels/timers. These library defaults are not repository product settings.
Logical concurrency bounds are not a hard process-memory or retained-history limit.

Worked examples, directly exercised in `tests/runner_execution.rs`:

- Two active branches plus a human question for ten seconds consume **ten**, not twenty
  or thirty. Once both branches join, another twenty seconds of human-only waiting consume
  zero by default (`mixed_parallel_work_counts_once_then_human_only_waiting_stops_the_clock`).
- A pause requested at zero with suspension confirmed two seconds later consumes two.
  Twenty paused seconds add zero; one resumed second makes three total
  (`administrative_pause_waits_for_quiescence_and_charges_cancellation_delay`).
- Nine of a ten-second budget survive shutdown, 10,000 seconds downtime, and 500 seconds
  rechecking an effective pause. One resumed second exhausts the original budget
  (`checkpointed_nine_of_ten_seconds_resumes_with_one_second_not_a_new_budget`).
- An unclean stop retains nine checkpointed seconds and discloses an unmeasured final
  interval. It does not guess that lost interval from 1,000 seconds downtime
  (`unclean_stop_discloses_unmeasured_time_instead_of_guessing_from_downtime`).

## Spent-budget handlers

Expiry is a persisted once-only latch. It abandons normal rounds and waits for proof that
old operations quiesced. Late old-branch completions cannot release an abandoned join.
Without a declared handler the run pauses and resume cannot replenish the budget.
With one, a new root token uses the suspended parent's captured context, not an arbitrary
branch's task. Administrative/shutdown holds prevent handler dispatch until explicit resume.

The handler runs under the **spent** budget without immediately retriggering it. Consumed
time can continue increasing, but is never reset. For example, a five-second expiry followed
by 1,000 explicitly included human-handler seconds records 1,005 seconds and the same
question identity, including after restart
(`runtime_handler_waits_for_quiescence_ignores_old_rounds_and_survives_restart_once`).
Normal terminal completion committed first stays terminal; expiry committed first cannot
be overturned by a late normal result. Neither outcome silently completes a Beads issue.

After completion, `handle.shutdown().await` and awaiting the join handle release local
ownership. A controller can retain its writer while serving inspection/duplicate receipts;
terminal completion itself does not silently start another delivery or update Beads.

See the [reconciliation table and failure traces](local-run-state.md#evidence-based-reconciliation)
and [runner coverage](runner-scenario-coverage.md) for concrete evidence. Integrated
trace/scenario acceptance passes; production integrations remain explicitly deferred.
