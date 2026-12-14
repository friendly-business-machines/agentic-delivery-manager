# Delivery roadmap

This records the high-level sequence agreed after the first delivery. It is a planning guide, not authorization to implement every stage. Each stage needs its own OpenSpec proposal, review, implementation authorization, verification, and archive. Large stages may be split into smaller changes during planning.

## 0. Factory definitions and validation — delivered

Delivered in commit `0c7fd69` and archived as `define-factory-configuration`:

- Convention-discovered settings, agents, prompts, workflows, helpers, and explicitly selected skills.
- Direct Monty definition evaluation into an owned Rust graph.
- Graph validation, pure decisions, deterministic snapshots, and fingerprints.
- Offline validation CLI, documentation, example factory, and regression tests.

That first slice is not a delivery executor. Its completed contracts live in [factory configuration](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/specs/factory-configuration/spec.md) and [workflow definition](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/specs/workflow-definition/spec.md).

## 1. Rust delivery runner and durable local state — implemented, verified, archived

Archived as [2026-12-12-add-delivery-runner](https://github.com/friendly-business-machines/agentic-delivery-manager/tree/main/openspec/changes/archive/2026-12-12-add-delivery-runner/)
after separately authorized implementation, verification, and correction of both critical
stop/recovery findings. All 28 tasks are complete; the new [delivery execution](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/specs/delivery-execution/spec.md)
and [local run state](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/specs/local-run-state/spec.md) contracts are synced.

Implemented execution-state contract:

- Frozen configuration for a proposal and explicit run, proposal, task, node-visit, and parallel-round identities.
- Rust/Tokio graph execution, loops, structured parallel branches, joins, and pending human decisions.
- Durable progress, scoped traversal counters, workflow runtime accounting, and explicit pause reasons.
- Graceful shutdown, cancellation coordination, and restart in the same surviving environment without blindly repeating completed or uncertain work.
- Fake adapters for deterministic execution, persistence, interruption, and restart tests.

This slice keeps live Pi, actual command execution and interactive human adapters, Beads coordination, Git worktrees, configuration-update operations, and a TUI out. Fake adapters must not silently turn into production integrations. Local persistence is not distributed ownership, and persisted intent does not prove an external operation happened exactly once.

### Confirmed runtime-accounting policy

The user confirmed both policies while planning the runner:

1. Exclude explicit administrative pauses and ADM shutdown/restart downtime from the workflow runtime budget.
2. Continue the workflow clock when a human-input branch waits but another branch is still working. With the default human-wait exclusion, suspend it for human-only waiting rather than letting one waiting branch hide the runtime of its siblings.

The definition describes one workflow duration, not summed branch durations, and
`count_human_wait = true` includes human-only waiting. Implemented pause acknowledgement
requires quiescence and a committed checkpoint; cancellation delay is chargeable. Effective
pause mode survives replacement-controller inspection. Consumed duration and once-only
expiry/handler state survive restart; unmeasured crash tails are disclosed, not guessed
from wall time.

### Verified implementation evidence

- Single Tokio state owner, bounded channels/in-flight operations, explicit task/session
  isolation, prescribed transitions, nested rounds, and no Python execution scheduler.
- Pinned bundled SQLite with transactions, foreign keys, WAL/full synchronous commits,
  private paths, OS writer lock/epochs, revision checks, and read-only inspection.
- An owned native storage thread per open writer avoids occupying Tokio's finite blocking
  pool while the controller lives; callers still bound the number of open stores.
- Evidence-based reconciliation and before/during/after-commit failure tests; no blind
  command retry, global ownership claim, or exactly-once external-effects promise.
- Verification corrections preempt stalled inspectors before suspension (including storage
  failure), retain real quiescence barriers, and preserve automatic cap pauses through
  repeated crashes during reconciliation without implicitly resuming siblings.
- All 55 delta scenarios map to executable tests, with archive-safe coverage checks.
  The integrated fixture matches logical traces at intent/start/receipt/join/pause/handler
  boundaries while separately disclosing expected epoch/revision/uncertainty differences.
- Formatting, Clippy, all-target checks/tests, strict active/main OpenSpec validation, and
  the existing example validator pass. CLI sentinels prove no run-store or delivery side
  effects and reject an unsupported `run` command.

See [runner usage and timing](delivery-runner.md), [local state/recovery](local-run-state.md),
and the [scenario checklist](runner-scenario-coverage.md). The detailed storage/API/default
choices are implementation choices from this change, not additional product decisions
retroactively attributed to the earlier timer-policy confirmation.

## First-class issue integrations — implemented and archived

[add-issue-tracker-integrations](https://github.com/friendly-business-machines/agentic-delivery-manager/tree/main/openspec/changes/archive/2026-12-13-add-issue-tracker-integrations/)
supplies frozen version-2 named connections, inert issue nodes, and direct Rust
adapters for Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues and Gitea Issues.
All six pass one fake-only lifecycle suite and all 65 scenarios have executable
coverage. See [provider support](issue-provider-support.md) and
[verification evidence](issue-verification.md) for restrictions and checks.

Durable preparation/send/result/publication/completion boundaries retain uncertainty
without replay. Credentials, bindings and file/workspace capabilities remain explicit.
Frozen legacy bytes/fingerprints remain inspectable; as approved during rebase,
legacy execution requires main's existing explicit store migration before resume,
not automatic conversion or deletion. No tracker live smoke, automatic claims,
closure, synchronization, or agent tool/MCP configuration is implied.

Issue and native execution adapters compose through distinct injected boundaries;
their combination does not certify production delivery or distributed ownership.

## 2. Execution adapters — implemented and archived

Archived change: [add-execution-adapters](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/changes/archive/2026-12-13-add-execution-adapters/proposal.md),
with a [ten-harness research matrix](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/changes/archive/2026-12-13-add-execution-adapters/research.md).
Implementation was separately authorized. The first batch targets shared adapter
contracts, Pi RPC, real commands, and a library human-question gateway; the other
nine harnesses remain explicit follow-on targets. The [explicit library adapters](execution-adapters.md)
now compose Pi, literal commands and durable human input with bounded service,
transport and joint-scope evidence. Live execution requires an embedding-provided
execution-scope mechanism, not a permissive PID-only stop check. The independent
[65-scenario map](adapter-scenario-coverage.md), integrated replacement/fault/pressure
checks and offline verification pass. [Deployment smoke](pi-profile-smoke.md) is
observed subscription-backed completion, but provider-side cancellation remains unproven;
deployment remains uncertified. Review, main-spec sync and archive are complete.
Git publication still requires separate authorization.

- Pi first behind a pluggable harness interface.
- Exactly the skills selected for each agent, without granting permissions implicitly.
- Real command execution and human-input interaction.
- Fresh sessions on new visits by default, task-local reuse when configured, preserved interrupted sessions, and bounded transient connection recovery.
- No automatic command retries; repetition requires an explicit workflow route.

### Requested harness support

The requested product scope includes:

- Pi.
- Claude Code.
- Codex.
- GitHub Copilot CLI.
- OpenCode.
- [Google Antigravity CLI](https://antigravity.google/product/antigravity-cli/).
- [Grok Build CLI/TUI](https://cursor.com/cli) (formerly Cursor CLI; one requested harness family, not two separate targets).
- Kimi Code.
- Qwen Code.
- [DeepSeek Harness](https://www.deepseek.com/en/harness/) ([official repository](https://github.com/deepseek-ai/deepseek-harness)).

Pi remains first in the agreed delivery sequence. This target list does not mean
adapters are implemented or that every harness must ship in the first adapter change.
Delivery batches, exact command/API integrations, and verified capabilities belong in
the next reviewed OpenSpec plan. Do not infer a harness's behavior from its model provider.

The [November 30, 2026 announcement](https://grok.com/news/cursor-is-now-grok-build)
confirms that Cursor and Grok Build coding products are unified under Grok Build,
with its terminal product using Cursor's agent harness. Legacy Cursor naming and
supported-version compatibility need verification, not a second product entry.
Google's linked page identifies its Antigravity terminal product. DeepSeek's linked
page identifies its open-source harness, currently in public preview, and documents
desktop/web surfaces; a web-launch command is not proof of a headless automation
protocol. Verify the actual integration, session, skill, cancellation, and recovery
capabilities of each target before specifying an adapter.

Real adapter implementation does not by itself establish that production proposal delivery is safe or fully integrated.

## 3. Issue-tracker workflow triggers

Implemented after separate authorization in the
[archived OpenSpec change](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/changes/archive/2026-12-14-add-factory-workflow-triggers/proposal.md),
now reviewed and archived. See [workflow starting triggers](workflow-triggers.md)
and the [scenario checklist](trigger-scenario-coverage.md). Fake-transport evidence
is not installed-tool/live-account compatibility or production deployment certification.

### First delivery: foreground library polling

- Every workflow needs a declared starting trigger. Add issue-tracker triggers as
  an available option alongside explicitly declared manual invocation.
- Define triggers and AND/OR criteria in Python workflow definitions; a match
  starts the owning workflow. Keep named tracker connections in `project.toml`.
  Workflows can share connections and declare triggers against multiple trackers.
- Make the triggering issue's qualified reference available as starting input.
  A workflow can interact with any configured tracker, not just its starting source.
- Ignore already-matching backlog by default at every startup, including restart.
  Workflow settings override project settings, which override ADM's built-in default.
  When backlog processing is enabled, prior executions do not disqualify an issue.
- After startup discovery, respond to newly observed matches, including older
  issues becoming eligible. An unchanged match does not repeatedly activate a
  trigger; observed departure and re-entry normally activate it again, configurable
  in the workflow definition. Polling can miss changes between checks.
- Preserve accepted activations and their execution identities for recovery.
  Recovery safety is not a permanent one-issue-to-one-execution restriction or an
  additional eligibility filter based on execution history.
- Support explicitly supplied real tracker integrations through the foreground
  library, with fake-transport tests and a runnable example. A functional CLI is
  not required for this delivery.

### Follow-ons: webhooks, external event intake, and further trigger types

- Add tracker webhooks and external event intake as alternatives to polling,
  respecting workflow-defined criteria and configured behavior. Retain activation
  attribution and recovery safety without imposing issue-to-execution cardinality.
- Support further workflow starting-trigger options beyond manual invocation and
  issue tracking in separately reviewed changes.
- These options do not imply a built-in detached delivery daemon.

Beads is one possible tracker, not a required coordination service. Claiming work,
completion, and handling initial or subsequent work belong to user-defined criteria
and workflow actions: authors can use separate workflows, branches within one
workflow, or another arrangement. No implicit claims, synchronization, closure, or
special rerun operation is introduced. Any distributed ownership service needs its
own reviewed proposal; a local runner lock is not a tracker ownership claim.

## 4. Repository operations and configuration updates

- Common recorded Git starting revisions for parallel work.
- Isolated writing worktrees and explicit integration/merge steps.
- Frozen in-flight configuration, queued updates between tasks, and confirmed rework plans for forced updates.
- Integration of runner, adapters, ownership, and repository isolation before enabling real proposal delivery.

Preserve evidence and uncertainty when work is interrupted; cancellation cannot undo external effects already performed.

## 5. Foreground TUI and operator experience

- Interactive run status, human choices, pause/resume, and recovery visibility.
- Confirmed graceful shutdown and a headless foreground mode.
- No built-in detached delivery daemon.

## Product constraints to preserve

Python defines; Rust executes. No Python delivery scheduler or retained interpreter continuation. Agents cannot invent graph edges. Every parallel section rejoins before normal execution leaves it. Repository files and tracker records are the cross-node handoff convention, not generic node-output expression schemas. Issue bindings are explicit; query results do not select or claim tasks. Successful workflow endpoints are factory-defined, not necessarily a merge or issue closure.

The fuller agreed contract is preserved in the [first change's archived design](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/changes/archive/2026-12-12-define-factory-configuration/design.md), especially sections 7–8. New proposals must distinguish these agreed constraints from their own proposed interfaces and unresolved choices.
