# Design

## Context

The existing library loads Python declarations into owned Rust graphs, freezes a selected workflow in a `FrozenRun`, and executes it through `Runner::spawn`. Tracker connections and direct issue operations already exist. The CLI only validates factories. Direct library startup is not currently an explicitly declared manual trigger.

The existing `IssueQuery` is flat; it is not a Boolean criteria language or change feed. Provider label/status semantics differ, and `IssueRecord` does not expose general issue creation/update timestamps. The visit-oriented issue executor also cannot honestly represent polling that happens before any run exists. These constraints require a trigger layer, not synthetic graph visits or timestamp assumptions.

See `proposal.md` for scope and the delta specs for behavior. The API spelling, format revision and storage choices below are implementation proposals for review, not additional product decisions attributed to the user.

## Goals / Non-Goals

**Goals:** Add issue-tracker triggers as an available option for a workflow starting point; explicitly declare manual invocation; evaluate grouped criteria; apply configured backlog/re-entry behavior; preserve individual activation recovery; compose real read integrations with the existing runner.

**Non-Goals:** A functional CLI, TUI, detached daemon, general trigger plugin system, arbitrary runtime Python predicates, distributed ownership or Git/worktree policy. No automatic claim, issue completion, first/subsequent-work classification, permanent execution-history eligibility filter, or special rerun operation. Work claiming and business policy belong to the author's workflow and tools.

## Decisions

### 1. Versioned starting-trigger declarations

Propose `schema_version = 3` for the trigger-aware format. New-format workflows require a nonempty list of named starting triggers. This keeps manual invocation explicit without silently reinterpreting old version-1/version-2 sources or frozen graphs. Preserve their declaration API source and canonical serialization through version-specific loading and wire dispatch; older saved factories remain readable under their existing contracts. Issue operations and connections remain available in the new format.

The alternative—adding an implicit manual trigger whenever declarations are absent—contradicts the agreed structural requirement. Changing older frozen bytes or API source would also break fingerprints. The new revision is the proposed compatibility solution; its numeric value is not a user-confirmed product requirement.

Illustrative, not implemented, syntax:

```toml
# .adm/project.toml
schema_version = 3
name = "example"

[issue_trackers.github]
provider = "github"
api_base = "https://api.github.com"
repository = "example/project"
credential_env = "ADM_GITHUB_TOKEN"

[trigger_defaults]
backlog = "ignore"
```

```python
from adm import workflow, manual_trigger, issue_trigger
from adm import and_, or_, status, label

workflow(
    "deliver", "implement", nodes, routes,
    triggers=[
        manual_trigger("operator"),
        issue_trigger(
            "ready", tracker="github",
            criteria=and_(
                status(name="open"),
                or_(label("ready"), label("urgent")),
            ),
            reactivate_on_reentry=True,
        ),
    ],
    backlog="include",  # Workflow override; omission inherits the project default.
)
```

Triggers are starting declarations, not executable graph visits. Their names are local to the workflow; they always start that workflow at its graph entry. Manual invocation is exposed only when declared. Multiple workflows can reference the same connection, and one workflow can declare triggers on different connections. No universal issue-to-execution cardinality is imposed.

### 2. Read-only Boolean matching

Normalize criteria into a bounded owned expression tree, not Python functions or shell strings. Initial condition vocabulary uses the existing native status, label, assignee, text and parent-query contracts where supported. AND/OR supply grouping; leaf values retain documented provider-native meanings. Empty criteria require explicit match-all. Do not silently interpret label lists differently on different trackers.

Provide a narrow read-only detection port below the visit layer, sharing provider request construction, credential handling, scoped transports and typed result validation. It must support real integrations, not only a fake match feed. It cannot mutate issues and must not fabricate run/visit IDs to call the existing visit executor.

Plan supported leaf reads into bounded query-bound scans and combine qualified issue-identity sets: intersection for AND and union for OR. Deduplicate alternative branches within one expression before evaluating a trigger match. Combining two satisfied alternatives is not two activations. An integration can push down an equivalent expression, but only with evidence that semantics are preserved. Unsupported leaves remain explicit unsupported results; there is no generic approximation or model-based eligibility decision.

A scan is not a point-in-time tracker snapshot or an event log. Preserve page completeness and query attribution. Missing entries from a failed, truncated or incomplete scan are unknown, not negative matches. Initialize a trigger's observation baseline only after complete bounded startup discovery. If that cannot be established, report initializing/degraded state rather than claim a reliable empty baseline. This can block activation for providers/scopes that cannot return adequate evidence; document the limitation instead of promising full coverage.

### 3. Backlog is a startup policy, including restart

Resolve backlog using workflow override, then project override, then built-in `ignore`. Capture the effective value and its source for inspection. A controller session has a fresh startup observation epoch; startup discovery identifies the currently matching set.

- `ignore`: record that set as already matching without activating it.
- `include`: accept startup matches according to the same declared criteria. Do not consult prior run completion or ownership to exclude them.

Apply this at every controller startup/restart. In particular, a match that appeared while ADM was stopped is backlog, not an automatic catch-up event under the default setting. Previously stored observations are evidence, not a reason to bypass this startup policy. Recover already accepted activations separately; ignoring backlog does not delete, reset or silently resume held executions.

Polling begins live observation after startup discovery. An older issue can become a new match; creation timestamps are unnecessary. Exact wall-clock eligibility at process launch is not claimed: startup discovery itself takes time and uses the provider's bounded reads.

### 4. Re-entry is a configured matching rule, not an execution lifecycle

Within an observation epoch, retain each trigger's qualified issue matching state. An unchanged positive observation produces no new activation. A reliable negative followed by a positive produces a new activation by default. Propose a workflow-declared per-issue-trigger `reactivate_on_reentry` Boolean, default true; false disables further observed re-entry activations for that issue during the epoch. Startup backlog handling is independent and does not become a lifetime once-per-issue rule.

A lost response or incomplete collection cannot reset an issue to nonmatching. If a removal and re-addition occur entirely between polls, the two positive observations do not prove re-entry. No attempt is made to infer missing tracker events.

Prior executions being active, successful or failed do not decide whether another configured activation is eligible. Resource bounds still apply; claiming work is left to user-defined actions. Do not introduce a rerun API, terminal-before-retry rule or original-workflow replay policy. Separate workflows or ordinary graph branches can handle initial and subsequent work without ADM classifying them.

### 5. Durable identity belongs to an activation, not permanently to an issue

Use a private versioned local SQLite trigger catalog with explicit initialize/open operations, a single local writer and read-only inspection. Keep observations, startup epochs, accepted activations and their run references. Credentials, issue bodies and raw responses do not belong in this catalog.

For polling, a qualified issue identity is connection plus provider location/scope plus stable native identity; incidental display/API metadata must not create false transitions. Each *observed matching occurrence* gets a distinct activation ID under its controller epoch and workflow/trigger identity. Accepting an occurrence and updating its observation state happen transactionally. A unique occurrence-to-activation association protects against replaying the same result; it is not a unique issue-to-run constraint. A later configured re-entry or included startup backlog can create another activation for the same issue.

Manual invocation similarly uses a distinct explicit invocation identity, with a retry of that same invocation referring to the same accepted activation. Resolve an existing invocation and verify its workflow/trigger/issue input before checking current declarations: an accepted invocation retains its frozen definition even if its trigger is renamed, becomes issue-only, or the workflow is removed. Only new invocations require a currently declared manual trigger. Two deliberate invocations are not collapsed just because their inputs happen to be equal. This is local acceptance integrity, not distributed ownership or exactly-once external effects.

Persist the activation ID, selected workflow, frozen factory/fingerprint, effective settings, qualified starting context and run ID before dispatch. Reserve bounded pending capacity in that transaction. If capacity is unavailable, do not consume the matching occurrence as though a run started; defer/revisit observations within documented bounds. Polling under pressure still has the same missed-intermediate-change limitation.

### 6. Recover startup without imposing work policy

The catalog and per-run store are separate durability boundaries:

1. Commit a pending activation with its immutable run ID and frozen input.
2. Build the run store in private attributed staging, then durably publish it without replacement under that run ID.
3. Verify the published header/input against the activation and commit readiness before dispatch.

Recovery of a pending activation reuses that ID. A store published before the readiness marker is verified, not duplicated. Attributable unpublished staging can be rebuilt because dispatch was prohibited; a missing ready store, mismatched input or corrupt catalog is a reported block, not permission to create substitute work. Existing runner intent, receipt, pause and uncertain-operation reconciliation remain authoritative after startup.

Restart can both recover old accepted activations and apply the new session's configured backlog handling. These are different operations. An intentional new startup with `include` can legitimately admit the same still-matching issue; recovery must not misrepresent that as the continuation of an older run. Do not use the activation log as a hidden issue eligibility filter.

### 7. Make the starting context available without choosing business actions

Store a typed origin: manual invocation or issue-tracker match, with workflow/trigger identity and the qualified issue reference when supplied. Preserve this envelope before first dispatch and reconstruct it during recovery. An issue starting a workflow is not automatically a proposal, branch-local task, claim or relationship to an issue on another tracker.

Expose the context through the embedding API and an explicit workflow-selected starting-issue reference mechanism. In the new format, issue operations can explicitly choose the triggering issue's connection and target together; normal named-connection/literal-target operations retain their existing meaning. Resolve that selection to an immutable qualified request before the existing durable send boundary. Manual invocation can supply a qualified issue input when the author needs it; absence of required issue input waits for explicit context before dispatch rather than guessing a target.

This is a reference mechanism, not an injected workflow action or a generic node-output expression language. It does not add comments, configure harness tools, pick graph routes or synchronize trackers. Agent/command integrations and repository handoffs remain explicit. A workflow may interact with other configured trackers using its own declared operations.

### 8. Foreground service and evidence

An embedding explicitly supplies tracker readers, credentials, project/environment identities, state roots, workspace/execution capabilities, clock, shutdown control and positive limits. Provide fair scheduling, per-trigger degradation/backoff, finite scans/ASTs, bounded observation and pending state, and stop fencing. Do not hide an unbounded queue behind unbounded issue history. Report saturation or baseline limits instead of claiming exhaustive discovery.

On shutdown, stop new polling and acceptance; use the existing runner's cancellation/quiescence/reconciliation rules. Share an opaque session-local `StopHandle` between the poller and catalog. Its stop request serializes with the final acceptance commit, not merely a check before an awaited storage operation: an already-committing receipt precedes the fence, while a prepared but uncommitted observation or manual activation rolls back if stopping wins. The request can wait behind an already-committing receipt and is not a clean-stop acknowledgement. Apply each execution's shutdown budget to its request, controller join and storage closure, including the branch where another handle already initiated shutdown.

Read-only inspection explains the effective backlog policy, baseline state, match observations, accepted activations and blocks without contacting a tracker. Catalog-only inspection marks execution recovery `NotInspected`. A composed `Catalog::inspect_runs` reads the supplied run root without writer leases or repair, reports typed storage/input/reconciliation blocks, and exposes phase, administrative holds and checkpoint uncertainty. Store snapshots are independently sampled, not an atomic cross-store or native-quiescence proof. Preserve credentials only in the explicitly supplied resolver and redact diagnostics.

Default acceptance uses real provider request-building paths behind fake process/HTTP transports, plus an end-to-end disposable foreground example. Installed-tool/live-account compatibility needs separate opt-in evidence. A functional CLI and a built-in trusted execution-scope provider are not acceptance requirements.

## Risks / Trade-offs

- Polling misses changes between observations → document observed-match semantics and retain webhooks/event intake as follow-ons.
- AND/OR can multiply requests and pagination can be incomplete → bound AST/scan work, preserve native capabilities, and report unknown/degraded rather than manufacture negatives.
- Backlog initialization may not fit provider completeness or storage limits → keep the affected trigger initializing/degraded and expose the reason; do not silently process backlog under the default ignore policy.
- Users can configure competing work or repeated backlog execution → supply no implicit ownership or history-based filter; users define criteria, claiming and workflow actions.
- Two local stores can diverge after interruption → gate dispatch on verified activation/run publication and fault-test each commit boundary.
- The new declaration API affects captured source and fingerprints → version it explicitly and retain older wire/API contracts; do not inject triggers into legacy snapshots.

## Migration Plan

Version-1/version-2 sources and frozen records keep their existing legacy contracts and direct library execution/recovery paths. They do not acquire an implicit trigger declaration or polling service. For the new trigger-aware format, users explicitly update their manifest and add starting-trigger declarations, including manual invocation where wanted. Version-specific frozen headers and integrity checks must support the new revision without changing earlier bytes. Any necessary store write upgrade remains explicit, exclusive and atomic.

Initialize the trigger catalog separately. On each new controller startup, recover accepted activation evidence and establish the configured backlog baseline for new detection. A controller uses its loaded factory snapshot for that session; changed definitions/settings take effect in a newly started session, while accepted activations retain their frozen definitions. Rollback stops the controller and preserves both catalog and run state; do not erase history to simulate work policy.
