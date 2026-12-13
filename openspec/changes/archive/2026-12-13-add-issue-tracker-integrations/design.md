# Design

## Context

See `proposal.md` for motivation and confirmed scope. This is a proposed implementation design, not authorization to implement or a claim that the selected interfaces are already product policy.

Observed on the worktree's committed base (`495872c`):

- `src/declaration_api.py` constructs inert dictionaries; `src/model.rs::Node` has agent, command, human, terminal, fork, and join variants. Commands have literal argv and mechanical exit outcomes.
- `src/sources.rs` strictly decodes a version-1 manifest; `src/loader.rs` captures source text and returns a version-1 `ResolvedFactory`. `FrozenRun::validate` and SQLite opening currently require version 1.
- `src/runner/ports.rs` dispatches agents/commands through `ExecutionPort`; the nonblocking `ContextPort` supplies an opaque `TaskId`, not a native issue reference or ownership claim. No live integrations exist on this branch.
- The reducer/coordinator commit intent before releasing effects and reconcile through operation identities. Records and run-store archive validation contain exhaustive node/completion matches that must be extended together.
- Existing specs prohibit generic node-output payloads and input-binding expressions. Durable repository files and issue records remain handoffs; first-class tracker steps do not require overturning that constraint.
- `src/main.rs` exposes offline factory validation only. The execution-adapters proposal in the primary checkout is uncommitted and is not present in this worktree. This change must not depend on its code or accidentally implement its harness/command adapters.

## Goals / Non-Goals

**Goals:** introduce a reusable issue operation boundary with an explicit workflow declaration, native provider semantics, bounded execution, attributable results, and restart behavior that does not guess whether a mutation happened. All six adapters must implement the basic fixture; optional features have a truthful capability matrix.

**Non-goals:** a standalone issue CLI, nested ADM commands, harness/MCP configuration, a production `adm run` frontend, generic node dataflow, automatic ready-task selection or ownership, issue synchronization, automatic issue closure/progress posting, repository worktree management, distributed fencing, and exactly-once remote effects. Agent actions through user-supplied tools remain outside ADM's tracker-operation journal.

## Decisions

### 1. First-class declaration, not a command wrapper

Add an `issue` declaration and owned `Node::Issue` variant. Proposed builder surface:

```python
from adm import issue

issue(
    "record_review",
    tracker="primary",
    operation="comment_add",
    target={"context": "task"},
    arguments={"body": "Review approved."},
    context="task",
    result_file="handoffs/{run}/{token}/{visit}.json",
)
```

This is a node excerpt, not a complete executable workflow: its containing graph must declare every applicable outcome route. The builder only constructs data. The Rust runner performs the operation; there is no host callback from Monty, generated argv, harness session, or nested `adm issue` invocation.

The node fields are `id`, `tracker`, `operation`, optional `target`, either `arguments` or `request_file`, optional `result_file`, and `context` (proposal by default). Omitted arguments mean an empty argument object; providing both argument sources is invalid. The operation schema determines whether a target is required or forbidden.

Fixed outcomes are `succeeded`, `not_found`, `unsupported`, `conflict`, and `failed`; collection operations additionally expose `empty`. All applicable routes are explicit, including for failures unlikely on one provider. Error details carry finer categories such as invalid input, authentication, permission, throttling, transport, and unsupported version. Unknown or partial mutation effects are **not** a completed outcome and do not take a route. No automatic transport retries in this initial change, including reads; a later explicit workflow visit is a distinct attempt.

**Alternative rejected:** the CLI/ordinary-command approach was rejected by the user. Provider-specific Python callbacks would also violate the inert-definition boundary. Fixed issue outcomes give explicit error routing without pretending command exits are domain results.

### 2. Version-2 project settings and explicit named connections

Use the existing project-settings manifest rather than a second live operational config file:

```toml
schema_version = 2
name = "example"

[issue_trackers.primary]
provider = "github"
api_base = "https://api.github.com"
repository = "example/project"
credential_env = "ADM_GITHUB_TOKEN"
```

Provider tags: `backlog_md`, `beads`, `github`, `linear`, `gitlab`, `gitea`. Nodes always name a connection; there is no implicit default or failover. Multiple named connections are supported without implying synchronization.

Use strict provider-specific settings: repository for GitHub/Gitea; API base and project ID/path for GitLab; team UUID and explicit API-key versus bearer authentication mode for Linear; project-relative local root and optional executable location for Backlog.md/Beads. Local roots must remain inside the selected project, with no ancestor-project discovery. Provider scope and API endpoint settings are nonsecret frozen data. Configuration contains credential references, never token values, credential-bearing URLs, arbitrary headers, arbitrary command templates, or login commands.

Freeze validated settings into `ResolvedFactory` alongside the graph and source provenance. Resolve credentials through an embedding-supplied credential port, with an opt-in environment-reference implementation; do not make the host environment available to definition Python. Rotation changes the secret value, not the frozen destination. The caller must not use a credential-reference resolver to redirect an existing run to a different provider/scope.

**Alternative rejected:** rereading a separate live config per node would undermine frozen runs and permit endpoint/repository changes midway through a workflow. A single global tracker would unnecessarily constrain explicit workflows; named connections have no additional automatic policy.

### 3. Bounded inputs and repository-file handoffs, not general dataflow

Inputs use one of two sources:

1. Inline inert argument data, with a literal native target or the closed selectors `{"context":"proposal"}` / `{"context":"task"}`.
2. A declared repository JSON request file resolved at activation. It supplies concrete operation fields and can supply a concrete qualified target when the node does not already declare one. Duplicate/conflicting targets, duplicate JSON keys, extra fields, and mismatched operation schemas are rejected. The file cannot override the node's connection, operation, executable, endpoint, routes, or credentials.

Literal native targets are qualified against the frozen connection and scope; API IDs and human-visible IDs remain distinct fields, not an untyped universal issue string. Current-context selectors require explicit embedding-supplied qualified bindings. Extend the run/visit data with version-2 binding records rather than parsing `ProposalId` or `TaskId`. The existing task-context port continues to supply identities; a separate nonblocking binding lookup supplies the corresponding tracker reference. Capture the selected reference once for the visit. Missing bindings wait, and parallel tokens retain distinct bindings. Queries do not bind tasks or establish ownership automatically.

Read request files asynchronously through a bounded workspace-file port before intent becomes dispatchable. Capture the resolved request and fingerprint durably. A crash or subsequent file edit must not change an existing visit's request. No JSONPath, Jinja, shell interpolation, cross-node output references, or Python reentry is introduced. An agent or independently prescribed action can produce a subsequent request file as an explicit handoff; ADM does not silently turn query results into task scheduling.

Results are versioned structured issue records, pages, comments, relationships, capabilities, or definitive errors, stored in the run store. A declared result artifact projects that exact result into the repository. Permit only run/token/visit path substitutions; require `{visit}` in result paths to prevent loop/parallel overwrites. Keep artifact references workspace-relative and visit-attributed. Use directory-relative, no-symlink traversal when opening paths, exclusive temporary files, atomic publication, and a destination reservation; an existing artifact is accepted only when its operation identity and content digest match. A crash-created artifact alone is not proof of remote execution. Repository files are not automatically committed or durable across environment loss.

This intentionally retains the existing no-generic-node-output-binding contract. Closed context target selection is analogous to execution context, not a reference to another node's output. The trade-off is that arbitrary automatic query-to-update field mapping remains outside this slice; it requires an explicit file-producing workflow action.

### 4. Operation and data model

Use a versioned typed request enum and result envelope; do not expose an arbitrary REST/GraphQL/CLI escape hatch. Preserve native data through documented typed fields and bounded allowlisted provider data, not raw transport dumps.

| Operation | Core inputs / result |
| --- | --- |
| `capabilities` | Implemented operations, fields, filters, relationship kinds, and availability evidence for this connection |
| `metadata` | Requested native status/label/assignee/schema metadata, with explicit unavailable categories |
| `list` | Native text search, declared status/label/assignee/parent filters, page size and opaque continuation; bounded issue page |
| `get` | Qualified target; one native issue |
| `create` | Title, optional description/native status/labels/assignees and allowlisted provider fields; created reference |
| `update` | Explicit patch, with omission distinct from clearing; updated issue or attributable acknowledgement |
| `transition` | Explicit native state/status target; no automatic lifecycle mapping |
| `comments_list` / `comment_add` | Page of native comments / one appended body and native comment reference where available |
| `relations_list` / `relation_add` / `relation_remove` | Native relationship identity, type, endpoints, and explicit blocking direction |

Label/assignee update fields use explicit set/add/remove forms, advertised separately in capabilities; set cannot be combined with add/remove. Empty sets explicitly clear a collection when supported. A single-assignee provider rejects multiple assignees rather than choosing one. If an incremental operation requires unsafe whole-collection read-modify-write, return unsupported; an explicit native set operation can still be advertised. A create/update with an unsupported requested field is rejected before any writes rather than partially applying the known subset. Do not build a multi-request mutation transaction with implied atomicity.

Native state vocabularies and state IDs are returned unchanged. GitHub/Gitea open/closed state is not equivalent to Linear team workflow state. Closing/reopening is expressed by an explicit native transition, not a universal completion policy. Keep parent-child and blocking relationships separate; `blocked_by(A,B)` means A depends on B. Cross-connection relationship mutation is unsupported even if the underlying products can be synchronized by other software.

Pagination returns explicit continuation and completeness information; do not automatically scan an entire project. Preserve provider query semantics. Filter PR/MR-shaped objects from issue-only surfaces without discarding pagination information; an empty filtered page with a continuation is not exhaustive. Provider 404 responses can mean missing or inaccessible: expose that diagnostic and do not claim global absence. HTTP 200 is not sufficient evidence for GraphQL success: check errors, required data, and mutation success flags.

### 5. Six provider contracts and evidence

Research used official documentation/source, not live authenticated calls. No local `bd`/`backlog` installation or account-level permissions have been verified. The following are proposed initial contract baselines; fixture/smoke evidence must be recorded before describing a feature as live-verified. Unknown versions are not automatically declared compatible.

| Provider | Proposed transport/baseline | Mapping and important limitations |
| --- | --- | --- |
| Backlog.md | User-installed `backlog`, release `v1.57.4` | JSON v1 task-list/task-view/search envelopes; create/edit native CLI; configured statuses, assignees, labels; comments via `task edit --comment`; direct dependencies are not the derived dependency graph. Create/edit are not assumed to have JSON output: use the pinned plain response for the new ID and a bounded JSON follow-up read. Lost/unparseable create output is uncertain, never create-again. Incremental dependency add/remove is unsupported where native `--dep` replaces the entire list. Read existing local config for metadata/safety; refuse auto-commit/remote-operation modes rather than changing user settings. |
| Beads | User-installed `bd`, release `v1.4.0`, explicit existing local store | JSON show/list/create/update, native close/reopen, comments, labels, and dependency commands. Do not call claim/ready/heartbeat/reclaim or use auto-continue/claim-next flags. Support existing embedded mode; server/proxy modes are permitted only with a verified no-auto-start configuration and preexisting infrastructure. Do not infer old Beads topology/lease guarantees from earlier project research. |
| GitHub Issues | REST with explicit API-version header; initial fixture baseline `2026-03-10` | Issues, comments, assignees/labels; dependencies and sub-issue APIs only when available. Distinguish issue number from API issue ID. Exclude pull requests. No `gh` subprocess or login dependency. |
| Linear | Public GraphQL endpoint and checked-in operation/schema excerpts from official SDK | Issue queries and create/update, team states, comments, native label/assignee UUIDs, and issue relations. Cursor pagination; verify errors and `success`, not only HTTP status. Preserve API-key versus bearer authentication mode. Restrict initial relationship kinds to blocks/related and parent handling; duplicate relations can merge issues and are not synthesized as ordinary links. |
| GitLab Issues | REST v4; selected project on GitLab.com or explicitly configured self-managed instance | Project ID/path is not issue IID; use notes for comments and links for supported related/blocks/is-blocked-by edges. Native tier/version/permission restrictions remain capability evidence. Do not emulate workflow statuses through labels or MR operations. |
| Gitea Issues | REST v1, release `1.24` API contract | Issue create/edit/state, labels/assignees/comments, and native dependency endpoints. Distinguish index and native issue ID; exclude pull requests. Do not assume Forgejo parity or newer `next` documentation describes this baseline. |

Official evidence inspected:

- [Backlog.md v1.57.4 CLI reference](https://github.com/MrLesk/Backlog.md/blob/v1.57.4/CLI-INSTRUCTIONS.md) and [CLI source](https://github.com/MrLesk/Backlog.md/blob/v1.57.4/src/cli.ts). Latest main inspected at `6f52ac15335382d6110a249863cea28bdcff9fe5`, but release source is authoritative for the initial adapter; do not rely on main-only features. The release docs specify JSON envelope version 1, pagination windows, append-only comments, and reserved comment delimiters.
- [Beads v1.4.0 CLI reference](https://github.com/steveyegge/beads/blob/v1.4.0/docs/CLI_REFERENCE.md). The upstream URL currently redirects to `gastownhall/beads`; record repository provenance with fixtures. Its docs describe embedded and multiple server modes and contain differing auto-start descriptions, so never infer safety from one generic paragraph. Verify the selected topology explicitly. Dolt's internal storage commits are distinct from repository Git commits/pushes.
- [GitHub issues](https://docs.github.com/en/rest/issues/issues), [comments](https://docs.github.com/en/rest/issues/comments), [dependencies](https://docs.github.com/en/rest/issues/issue-dependencies?apiVersion=2026-03-10), and [sub-issues](https://docs.github.com/en/rest/issues/sub-issues).
- [Linear GraphQL guide](https://linear.app/developers/graphql), [pagination](https://linear.app/developers/pagination), and [official schema](https://github.com/linear/linear/blob/master/packages/sdk/src/schema.graphql). Pin the schema excerpt's source revision and digest in fixtures; the guide alone does not define all relation mutations.
- [GitLab issues](https://docs.gitlab.com/api/issues/), [notes](https://docs.gitlab.com/api/notes/), and [issue links](https://docs.gitlab.com/api/issue_links/).
- [Gitea release/v1.24 Swagger source](https://github.com/go-gitea/gitea/blob/release/v1.24/templates/swagger/v1_json.tmpl), including `issueCreateIssueDependencies` and `issueRemoveIssueDependencies`. Pin excerpts rather than treating moving release-branch content as immutable.

**Alternatives rejected:** direct modification of Backlog Markdown or the Beads database would couple ADM to storage internals and bypass native validation. Remote provider CLIs would add four more installation/authentication contracts; direct HTTP offers explicit destination/credential control. Native local tools are implementation details inside an issue adapter, not workflow command wrappers.

### 6. Execution architecture and crash boundaries

Add typed `RequestKind::Issue` and issue completion/result records to the version-2 execution boundary. An explicitly constructed dispatch mux sends issue requests to an `IssueExecutor` and delegates agent/command requests to the caller's existing executor. Do not default to a production integration registry. Fakes implement the same issue request/result contracts and never fall back to live execution.

The coordinator remains the sole run-state writer; no adapter opens its own uncontrolled SQLite writer. Extend its effect pipeline with bounded file preparation, durable send release, typed result delivery, artifact projection, and final completion. Suggested issue journal stages:

```text
Resolve inputs --> Prepared --> MayHaveStarted --> ResultRecorded
                       |              |                  |
                       |              v                  v
                       |        Reconciliation      Publish artifact
                       |              |                  |
                       +-- safe send  +-- evidence ------+
                                                         |
                                                         v
                                                Final completion/route
```

1. Allocate the visit/operation and prepare the concrete request without contacting the tracker. Commit `Prepared` with the request/binding/digest. A missing context binding remains waiting; invalid file data produces a durable local rejection without a provider call.
2. Commit `MayHaveStarted` before granting exactly one local send permit to that operation. A crash after this commit but before actual send is conservatively uncertain. Local adapter memory or an empty process table cannot undo that fact.
3. The issue executor performs one logical native mutation at most, with bounded metadata/lookup reads where required. Provider transport must not transparently retry mutation requests. Cancellation/dropped futures cannot reset the send stage.
4. Persist an attributable typed result first, without advancing the graph. No durable acknowledgement to the producer before this commit. If effect status is unknown or partial, record evidence/uncertainty instead of a completed failure.
5. Project a requested repository artifact from `ResultRecorded`; if absent, this stage is a no-op. Retry only this local projection after interruption, comparing operation/content identity. Publication failure blocks successors but does not call the tracker again.
6. Atomically accept the issue completion, archive its result/receipt reference, apply its declared route/counter, and advance. Repeated deliveries and result/transition recovery must be idempotent.

A single execution slot is held through these stages; preparation/network/artifact work is asynchronous or on bounded workers, never blocking the Tokio state owner. Nonhuman work and cancellation delay retain the runner's runtime-accounting policy. A runtime handler cannot bypass unresolved issue effects or quiescence requirements.

`inspect` answers from durable journal evidence and, when authoritative, attributable provider receipts. `Prepared` proves the send was not released. `ResultRecorded` proves the received result and can replay only publication/transition. `MayHaveStarted` without a recorded result is unknown by default, including for read operations in this initial slice. Matching current remote fields does not attribute an earlier operation.

Provide an embedding-only guarded reconciliation method/control with operation/visit/epoch, expected revision, typed evidence, and provenance. Accept only schema-valid outcomes and evidence within the configured trust boundary; evidence is a supplied attestation, not independently proven by ADM. Retain it in history. It cannot alter the original request or graph or silently create a replacement attempt. No new operator CLI/TUI is included. Cross-process/network reconciliation protocols and automatic provider-specific idempotency are not promised.

### 7. Transport and filesystem safety

HTTP: use an MSRV-compatible Rust HTTP client with rustls, explicit TLS verification, finite overall/connect deadlines, streaming byte bounds, no automatic redirects, and fixed configured origins. Do not follow authenticated pagination URLs outside the configured API base; treat continuation as validated data, not arbitrary URL execution. Never log request headers or raw provider bodies. Redact resolved credential values before persistence/error projection, and preserve bounded safe diagnostic codes.

Processes: invoke pinned native tool protocols with argv arrays and no shell, closed stdin, explicit contained cwd, a minimal allowlisted environment, and finite output/process bounds. Validate identifiers and option-like positional data against each native protocol; use explicit option values and supported end-of-options syntax. Do not run `npx`, installers, editors, interactive prompts, init/login/server-start, or implicit Git commands. Honor or reject user tool settings that would enable administration; never rewrite those settings silently. Local hooks/native tool internals are not an OS sandbox: document prerequisites, and require an embedding-provided process scope for tracked subprocess cancellation. If unavailable, fail preflight rather than claim PID-only cancellation stops all work. Do not transfer credentials between provider connections or into harnesses.

Suggested finite defaults: 30-second call deadline, 5-second HTTP connect deadline, 1 MiB concrete request, 8 MiB response/result per operation, 64 KiB sanitized diagnostic, 100 requested collection items, and a per-connection ceiling of four concurrent calls within the runner's global capacity. Explicit metadata/verification reads share a bounded per-operation request budget (maximum 16); no unbounded discovery, retry, or pagination loops. Bounds are host-configurable but cannot be disabled by workflow Python. Library/dependency patch versions are chosen and locked during implementation, without changing these contracts.

### 8. Version and compatibility policy

Support both version-1 and version-2 **wire representations**, rather than deserializing legacy records into a new shape and assuming their fingerprints still match. Preserve saved version-1 canonical bytes/field ordering and original captured declaration API. Newly loaded definitions may have a new fingerprint because the captured declaration API has changed; that is not a mutation of an old snapshot.

- Version-1 manifests continue to load; they reject issue nodes/settings explicitly. Their saved runs continue to inspect/resume using legacy record validation and transitions.
- Version-2 manifests and resolved factories carry named connections and issue nodes. All newly created version-2 runs use a version-2 header and SQLite store schema, including the issue operation journal and binding records.
- Read/open version-1 stores using the existing schema without alteration. Do not add version-2 tables to them or convert in-flight visits. Use explicit version dispatch for headers, canonical serialization, record validation, commits, and archive inspection; common graph-execution code can be shared behind that boundary.
- Validate fingerprints and cross-record invariants before any execution. Unknown versions fail closed. There is no implicit migration or automatic replacement run.

This is more work than rejecting all old runs, but respects the project's existing restart contract and avoids a silent schema rewrite. Existing fakes, command outcomes, session reuse, limits, and human waiting retain their contracts. The new public library variants can require exhaustive-match updates in embedders; document that API change.

### 9. Verification and delivery ordering

Implement shared types/version boundaries, offline definitions, durable stages, and fake runner scenarios before live providers. Then deliver local and hosted providers against pinned fixtures, followed by complete examples and end-to-end verification. Internal task ordering is not permission to ship placeholder integrations for any of the six requested trackers.

Maintain an archive-safe scenario coverage checklist, following the existing `tests/coverage.rs` and `tests/runner_documentation.rs` patterns. Test every delta scenario, each fixed outcome, six-provider basic conformance, native field/relationship cases, bound failures, credential redaction, and no implicit harness setup/lifecycle effects. Crash/restart tests cover before/after preparation, send release, result persistence, artifact publication, and final advancement; compare with uninterrupted traces and disclose expected uncertainty after send release.

Default tests use fake HTTP/process ports, not credentials, installed provider CLIs, or production services. An explicit optional sandbox suite can validate native tool versions/API scopes in user-selected disposable projects. Passing fixtures is contract verification, not proof that live permissions/topologies are supported everywhere.

Keep `adm factory validate`, all existing tests, and the original example passing; no `adm run` or live command/harness adapter is added. README/roadmap updates must describe issue operations as user-controlled workflow capabilities, distinguish remaining automatic coordination, and avoid rewriting unrelated uncommitted primary-checkout work.

## Risks / Trade-offs

- [Many providers and versioned runner changes make this a large change] -> Shared conformance suites and ordered milestones; keep all-six completion visible and require a newly reviewed scope change if splitting delivery becomes necessary.
- [Network/CLI calls may apply before a crash or cancellation] -> Persist send uncertainty; never infer nonexecution from cancellation or current state; require explicit attributable reconciliation.
- [Direct integrations are mistaken for agent tools] -> Keep the ports, credentials, docs, and tests separate; no harness tool injection or guarantees for unjournaled agent actions.
- [Provider metadata, editions, and permissions vary] -> Advertise conditional/unknown capabilities and preserve diagnostics; do not force status/dependency parity.
- [Native tools can perform hooks, auto-start, or auto-commit] -> Pin protocols, require safe preconditions/process scope, fail preflight, and document native behavior rather than silently changing user configuration.
- [Request/result files cross database/filesystem atomicity boundaries] -> Persist immutable requests/results, use safe atomic projections and a successor barrier; replay publication, never the provider mutation.
- [Secrets may appear in provider diagnostics] -> Allowlisted result/diagnostic fields and redaction before persistence; do not retain raw debug dumps.
- [Legacy fingerprints are invalidated by defaulted fields] -> Explicit versioned wire representations and fixtures generated by the old implementation, not synthetic new-format legacy objects.

## Migration Plan

No automatic project or store migration. Existing version-1 projects and runs continue unchanged. Users opt a new factory into version 2 and declare named connections; newly started runs capture those settings. Users provision native tools, safe tracker configuration, credentials, and any agent tools themselves. The embedding explicitly constructs tracker integrations and a workspace/process scope.

Rollback retains the old binary for version-1 runs. An old binary must refuse version-2 factories/stores; do not downgrade them or delete evidence. Tracker mutations already performed cannot be rolled back by reverting ADM code. Archive only after requirements/scenarios, all-six completion, compatibility, and safety verification have been reviewed.
