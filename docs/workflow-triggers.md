# Workflow starting triggers

The trigger-aware factory format is `schema_version = 3`. Tracker connections remain
in `.adm/project.toml`; starting triggers belong in Python workflow definitions.
Every version-3 workflow must declare at least one named starting trigger. Manual
invocation must be declared; it is not automatically added to issue-only workflows.
Version-1/version-2 sources and saved factories retain their older contracts. To
adopt starting triggers, explicitly change the manifest version and add declarations.
There is no automatic snapshot rewrite or source migration.

```python
from adm import workflow, manual_trigger, issue_trigger
from adm import and_, or_, status, label

workflow("deliver", "done", nodes, routes, triggers=[
    manual_trigger("operator"),
    issue_trigger("ready", tracker="github", criteria=and_(
        status(name="open"), or_(label("ready"), label("urgent"))),
        reactivate_on_reentry=True),
])
```

`and_` and `or_` preserve grouping in one trigger. Their child groups must not be
empty. Leaf constructors are `status(id=..., name=...)`, `label(value)`,
`assignee(value)`, `text(value)`, `parent(qualified_issue_reference)` and explicit
`match_all()`. Expressions are limited to 128 nodes and 16 nested levels.
Native status/field values are provider-specific; expression validity does not
prove a particular provider or account supports a leaf condition. Unsupported
conditions must be reported, not approximated or discarded.

Trigger IDs are unique within a workflow. Connections can be shared between
workflows, and a workflow can declare sources from several trackers. Satisfying
both alternatives in one OR expression is one match of that trigger.

## Backlog and re-entry

The built-in backlog policy is `ignore`: matching issues found during startup
discovery are recorded without starting workflows. This applies on restart too,
including matches that appeared while ADM was stopped. Override the project default:

```toml
[trigger_defaults]
backlog = "include"
```

Or set `backlog="ignore"` or `backlog="include"` on `workflow(...)`. An explicit
workflow setting wins over the project setting, which wins over the built-in
default. Omission means inheritance. Including backlog does not exclude issues
because an earlier workflow executed for them.

After startup discovery, a newly matching issue can start the workflow even if
it was created long ago. Remaining matched across polls does not repeatedly start
it. Observed departure and re-entry activate it again by default;
`reactivate_on_reentry=False` disables re-entry activation for that issue within
the observation epoch. Startup backlog policy is independent. Polling can miss
changes occurring entirely between checks; it is not an event history.

## Read integration and discovery evidence

`triggers::discovery::IntegratedReader` explicitly composes `TrackerIntegrations`
and a credential resolver. Discovery is list-only and shares the actual provider
request builders; native calls have `NativeCallId::Discovery` affinity, not fabricated
workflow run/visit identities. All six existing provider builders have fake-transport
read conformance. This is not installed-tool or live-account certification.

`Scan` evaluates bounded leaf queries using set intersection for AND and union for
OR. Positive alternatives are deduplicated within one expression. Each scan advances
in finite page turns and only returns a complete match set after all required reads
complete. Invalid/repeated continuations, unsupported conditions, permission errors
and incomplete responses cannot become false negative matches. `Poller` services
rules in round-robin turns with per-rule bounded backoff and a shutdown fence.

| Provider | Native leaf semantics / limitations |
| --- | --- |
| GitHub | Native open/closed state, label and assignee filters; text is an escaped literal search phrase, not arbitrary search qualifiers. |
| Linear | Native state/team UUIDs and label/user identities; text follows the native search endpoint. |
| GitLab | Native opened/closed state and project-scoped search; native permissions/features still apply. |
| Gitea | Single-label reads use native roster validation; ambiguous multi-label native requests are not assigned invented semantics. |
| Beads | Native status and label reads; bounded results can be incomplete without continuation. |
| Backlog.md | Native status/label reads and fuzzy text search; offset pagination is not snapshot isolation. |

See [provider support](issue-provider-support.md) and the provider-specific documents
linked there. Boolean grouping does not erase differences between native field or
text semantics. A scope that cannot supply complete startup discovery stays
initializing/degraded; a truncated page is not an empty backlog. A scan is not a
point-in-time snapshot or a tracker edit log.

## Starting input and authored interactions

A trigger-started execution retains its named trigger and qualified issue reference
in `FrozenRun.starting`. This does not assign a branch-local task, a proposal issue,
a claim, or a relationship to another tracker. Embeddings receive that context in
`ExecutionFactory::prepare` and choose their adapters/capabilities explicitly.

When an author wants an issue operation to target whichever issue started the
workflow, version 3 provides an explicit selector:

```python
from adm import issue, starting_issue

issue("read_source", operation="get", target=starting_issue())
```

This selects the source connection and target together. Normal `tracker="name"`
and literal/context targets keep their existing behavior, including explicit
interactions with other trackers. This selector does not insert an operation into
a workflow or configure tracker tools in an agent harness. Manual invocation may
supply a qualified issue reference; if a selected step needs one and none was
supplied, that step waits without guessing or calling a provider.

## Foreground library construction

The complete compiling [foreground example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/trigger-runner.rs) composes:

1. A version-3 frozen factory and explicitly initialized or reopened `Catalog`.
2. `IntegratedReader` with named `TrackerIntegrations`, credential resolver and
   bounded credential preparation. The example explicitly chooses fake HTTP
   backends, not live accounts.
3. An `ExecutionFactory` supplying each accepted execution's adapters, context port,
   clock and options from its captured factory. Real command/harness execution still
   requires an embedding-provided conformant scope and workspace authority.
4. `Foreground::start` with run storage and finite polling/active-run limits.
5. Explicit manual `invoke`, scheduling `step` or foreground `run`, and `shutdown`.
   `poll_now` is an explicit host scheduling hint, not an eligibility override.
   Call `stop_handle().request_stop()` to fence new polling and acceptance;
   `is_requested()` reports that session-local fence. This is an opaque `StopHandle`,
   not a writable atomic flag. Stopping and acceptance commits serialize: a
   transaction already committing finishes before the stop request returns, while
   an acceptance still being prepared rolls back if the stop fence wins. Only
   completed shutdown establishes the stop/reconciliation result. Each execution's
   shutdown deadline covers its request, controller join and storage closure,
   including executions already stopping through an exposed runner handle.

```sh
cargo run --example trigger-runner
cargo test --test trigger_foreground
```

The example covers two tracker sources, AND/OR matching, manual starts, ignored and
included backlog, new matches, and re-entry. It asserts read-only provider traffic.
It uses private disposable state **only because all provider and execution effects
are fake**. Live embeddings must retain state and supply real integrations explicitly.
There is no fake-to-live fallback or requirement to ship a functional CLI here.

## Observation state versus execution recovery

A new foreground session applies its configured startup backlog policy, including
after restart. With `include`, an issue can legitimately start new work even if it
was involved in an earlier execution. No execution-history filter is added. Matching
state changes—not worker completion—determine live trigger activations. Authors
supply any claims, completion rules and initial/subsequent-work branches themselves.

Accepted activations have durable identities independent of their issue identity.
A retry with the same manual invocation identity and input returns its accepted
activation before checking current declarations, including after a trigger is
renamed, becomes issue-only, or its workflow is removed. New invocations still
require a currently declared manual trigger; reusing an identity for different
workflow, trigger or issue input is rejected.
Recovery of an interrupted activation retains its original frozen factory, starting
input, run, visits and pending questions. Pending run initialization uses attributed
private staging, atomic no-replace publication and verified readiness before dispatch.
The current publication implementation supports Linux; unsupported hosts refuse
publication rather than using an overwrite-prone fallback. Missing ready state,
changed input or unknown external effects block recovery instead of creating substitute
work. A new session's backlog activations remain separate from recovered executions.

The catalog uses a private 0700 directory, 0600 files, bundled SQLite transactions,
WAL/full synchronous writes, a local writer lock and an owned native storage thread.
Initialize it explicitly once; ordinary reopen never initializes fresh history on
error. Local locks and activation receipts are not distributed ownership or an
exactly-once guarantee about external effects. Pending capacity is released only
from the matching run's durable terminal evidence, not by closing a tracker issue.
A backlog larger than pending capacity can be admitted in bounded batches; deferred
matches are not marked as already started.

`Catalog::inspect(root, limit)` reads committed settings and their inheritance source,
initialization/matching state, typed discovery problems and activation references
without tracker access or credential resolution. Its per-activation recovery status
is explicitly `NotInspected`, not an assertion that execution storage is healthy.
Use `Catalog::inspect_runs(root, runs, limit)` to compose read-only execution evidence:
missing ready stores, corrupt/unreadable stores, mismatched frozen input, invalid
pending progress or terminal evidence, and reconciliation-required state have typed
`RecoveryBlock` reasons. A pending activation without a published store is
`Unpublished`; published state includes phase, administrative hold and checkpoint
uncertainty. Inspection works while writers are held and never creates, repairs,
resumes or dispatches work. Catalog and run stores are independently sampled, not
a cross-store point-in-time snapshot; resample if concurrent progress changes them.
Published storage alone does not establish native quiescence. Lists are bounded
and disclose truncation. A stop preserves accepted work; uncertainty produces an
unclean-stop report, not a claim of quiescence. `DetectionPort` implementations must explicitly
implement local-scope settlement. `IntegratedReader` retains up to 128 unsettled
read identities and requires native stopped evidence before clearing them; lost
or over-limit settlement evidence cannot become a clean-stop acknowledgement.
Embeddings must retain their scope broker and its evidence through failed controller
lifetimes. Constructing a fresh reader is not proof that an earlier reader's
processes stopped. HTTP read cleanup does not attest remote provider cancellation.
Dropping a controller is not orderly shutdown.
See the [scenario checklist](trigger-scenario-coverage.md) and
[implementation verification record](trigger-verification.md).

## Validation and boundaries

```sh
cargo run -- factory validate --project examples/trigger-workflow
```

Validation loads inert definitions without resolving credentials, polling,
opening a trigger catalog, invoking manual triggers, or starting execution.
The example's connections name fictitious user-selected targets. Validation does
not verify live tracker compatibility. A functional CLI, implicit issue claims,
a special rerun operation and detached delivery services are not provided by this
change. Work ownership, completion, and initial/subsequent-work policy belong to
the author's workflow actions and criteria.
