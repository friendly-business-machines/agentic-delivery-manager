# Design

## Context

See `proposal.md` for motivation and `specs/` for the behavior contract. The repository has project notes and OpenSpec scaffolding, but no Rust package, implementation, tests, or released factory schema. This revision replaces the earlier draft after the design interview; it is not a migration of deployed users.

The agreed boundary is **Python defines; Rust executes**. Monty evaluates workflow construction, then leaves the delivery path. Rust/Tokio will own execution, concurrency, and durable state in subsequent changes.

The product decisions in section 8 and direct in-process Monty embedding are agreed. Concrete paths, public builder signatures, field spellings, and budget values below remain proposed implementation interfaces for review, not additional decisions attributed to the user.

## Goals / Non-Goals

**Goals:**
- Produce a data-only Rust definition that a future runner can freeze, inspect, persist, and execute without a Python continuation.
- Support reusable definitions without allowing validation to perform delivery actions.
- Validate sequential and structured-parallel control flow, task/proposal policy scopes, and source references offline.
- Keep the first implementation slice testable without Pi, Beads, credentials, a Git worktree manager, or a delivery scheduler.

**Non-Goals:**
- Do not build a Tokio delivery scheduler, execute nodes, create worktrees, acquire claims, or implement a TUI in this change.
- Do not make Python the runtime orchestrator, transport node output payloads, add custom node plugins, or require recovery entrypoints in workflows.
- Do not claim that successful validation establishes execution readiness, safe commands, distributed ownership, or exactly-once external effects.

## Decisions

### 1. Project settings and convention-based discovery

Proposed layout in a user's repository:

```text
.adm/
  project.toml
  agents/
    developer.yaml
    reviewer.yaml
  prompts/
    developer.md
    reviewer.md
  skills/
    code-review/
      SKILL.md
      references/
      scripts/
  workflows/
    delivery.py
    lib/
      helpers.py
```

```toml
schema_version = 1
name = "example-project"
```

An agent file contains one definition:

```yaml
id: reviewer
harness: pi
instructions_file: ../prompts/reviewer.md
skills:
  - code-review
```

`instructions` is the inline alternative; exactly one source is permitted. The manifest's version governs the discovered YAML, Python declaration API, and normalized graph shape. `project.toml` contains project settings, not a registry of individual files.

Default discovery conventions:
- Recursively load `.yaml` and `.yml` agent definitions under `agents/`.
- Recursively discover `.py` workflow entrypoints under `workflows/`, excluding its `lib/` subtree and `__init__.py` files.
- Capture helper modules under `workflows/lib/` for imports such as `from lib.helpers import ...`. Do not treat them as workflow entrypoints.
- Resolve Markdown prompts when referenced by an agent; no separate prompt inventory is required.
- Discover standard Agent Skills bundles under `skills/` by `SKILL.md`. A discovered bundle is catalog content, not automatic agent availability. Stop discovering nested skills once a bundle root is found; its remaining files are resources.

Optional `agents_dir`, `workflows_dir`, and `skills_dir` settings can relocate the discovery roots. The helper subtree remains `<workflows_dir>/lib/`. Adding an agent, workflow, helper, or skill requires no TOML edit. Sort captured paths deterministically, preserve source provenance, and reject duplicate definition/module/skill identities rather than silently applying precedence. The supplied `adm` module cannot be shadowed. This is bounded convention-based discovery, not an unrestricted Python import path.

Each agent's `skills` list explicitly selects available skill names and defaults to empty. Reject unknown and repeated references. Parse standard `SKILL.md` metadata, including its required name and description; preserve supported optional metadata without interpreting it as authorization. Availability does not force invocation or concatenate every skill into the agent's base prompt. A skill's scripts and resources are not workflow nodes or Python helper imports, and are never executed by validation.

Capture selected bundle text and supporting files as data, preserving bundle-relative paths. Bundle resources and symlink targets must remain within both the bundle and project; bound their total size separately from Python source. Shared bundles can be captured once and referenced by several explicitly configured agents. Future harness adapters must expose only each agent's selected factory skills, not silently augment them with the entire factory catalog or ambient harness skill directories. Actual skill presentation, invocation, and tool permissions remain adapter/execution work.

Canonicalize the project root, manifest, discovery roots, and discovered/referenced targets before reading contents. Reject external symlink targets and directory cycles while traversing. Directory overrides are relative to the manifest directory; instruction references are relative to the agent file. Reject absolute references and canonical escapes, including a symlinked manifest. Capture discovered definition source, referenced prompts, and selected skill bundle bytes before evaluation. Pass only the declaration/helper source required by Monty to the evaluator, so it sees neither skill scripts nor live filesystem mounts. A returned factory keeps its captured file set; later additions or edits affect only subsequent loads. Path checks protect against accidental escapes; hostile concurrent filesystem mutation requires stronger measures than canonicalization alone.

Alternative: keep YAML workflow definitions as well. Not selected: Python replaces the workflow format rather than introducing two equivalent frontends in the first slice. YAML remains for agents; Markdown remains for instructions.

### 2. Monty is a bounded definition frontend

Supply a small pure-Python `adm` declaration module and captured, convention-discovered `lib` helper modules to Monty. Builders return plain data; they do not call delivery adapters. Read each workflow entry file's final expression as one workflow declaration, check the returned Monty values, then normalize them into Rust graph types.

The API uses lists of declarations rather than dictionaries keyed by ID, so repeated node IDs and routes cannot disappear through Python dictionary overwrites. Validate duplicate IDs after conversion. Arbitrary dictionaries supplied by a user still must satisfy the wire schema; Monty success is not validation success.

Support ordinary functions and discovered helper imports. Do not expose command, agent, Beads, network, environment, clock, random-data, or arbitrary file callbacks during construction. Restrict imports to the declaration API and supplied helper sources; the implementation must test this against the pinned Monty version, including builtin import paths. Reject async/live continuation results: nothing in a completed factory requires Python scheduling or later calls into Monty.

Python `for` loops can construct repeated declarations from static inputs. Actual delivery loops remain graph routes. A workflow cannot query today's ready tasks during definition loading and substitute those observations for a prescribed runtime selection loop.

Alternative: Python calls asynchronous delivery functions whose Rust callbacks perform work. Rejected for this product model: although Rust could run the work concurrently, it would leave live workflow control in the Python interpreter instead of the frozen Rust graph.

### 3. Definition API and normalized graph

Proposed public constructors:

| Constructor | Declaration |
| --- | --- |
| `workflow(id, entry, nodes, routes, ...)` | One graph and its optional runtime budget |
| `agent(id, agent, outcomes, context="proposal", session="fresh")` | Agent reference and outcome vocabulary |
| `command(id, argv, context="proposal")` | Literal argv; mechanical process outcomes |
| `human(id, question, choices, context="proposal")` | Configured question and named choice labels |
| `terminal(id, label, result)` | Explicit workflow endpoint |
| `fork(id, branches, join)` | Branch entry IDs and matching join |
| `join(id, fork, next)` | Owning fork and continuation |
| `route(source, outcome, target, ...)` | One named branch with optional traversal policy |

`context` is a declaration of `proposal` or `task` execution context, not a hardcoded Beads issue ID or a Python data binding. The later task-selection/claim layer must establish runtime identities for those contexts. This change validates context annotations and pure policy decisions over supplied identities; it does not invent a live current-task protocol.

A small executable-definition example, not a complete production factory:

```python
from adm import workflow, agent, command, human, terminal, route

workflow(
    id="delivery",
    entry="implement",
    nodes=[
        agent("implement", agent="developer", outcomes=["ready"]),
        command("test", argv=["cargo", "test"]),
        human("help", question="What should happen next?",
              choices={"retry": "Run tests again", "stop": "Stop delivery"}),
        terminal("done", label="Configured checks complete", result="succeeded"),
        terminal("blocked", label="Operator stopped delivery", result="blocked"),
    ],
    routes=[
        route("implement", "ready", "test"),
        route("test", "exited_zero", "done"),
        route("test", "exited_nonzero", "help"),
        route("test", "launch_error", "help"),
        route("help", "retry", "test"),
        route("help", "stop", "blocked"),
    ],
)
```

This example has no hidden verification, retry, issue-closing, or merge behavior. The user explicitly chose what a zero exit means for this graph. The repeated command is authorized by a human-selected route, not an engine-added retry. Larger examples must demonstrate a proposal task-selection loop, task contexts, and a parallel section.

Normalize into typed Rust node/control variants, explicit routes, scope/session policy enums, optional limits, and source provenance. The graph contains no callables, interpreter handles, open files, or runtime adapter objects. Canonical serialization and a content fingerprint cover the captured manifest, definitions, helper/API source version, resolved prompts, explicit skill availability and selected bundle contents, and graph using project-relative and bundle-relative paths. Fingerprinting is an identity aid, not an authorization mechanism.

Alternative: retain a Monty snapshot and resume Python during delivery. Rejected: a definition snapshot is not the workflow execution state, and interpreter continuation would undermine the Rust-owned control-flow boundary.

### 4. Graph checks, joins, and pure policy decisions

Validate shapes, references, and node-specific fields before graph analysis. Reject missing entry/destinations, unreachable instantiated nodes, and nodes with no possible path to a terminal. Include declared limit-handler destinations when checking references and reachability. Permit cycles without requiring caps.

For executable nodes, require exact outcome/route coverage:
- Agents choose their named vocabulary; malformed or undeclared completed outcomes have no fallback route.
- Commands have `exited_zero`, `exited_nonzero`, and `launch_error`, with no automatic retry field. Preserve supplied exit codes in future receipts; exit status alone is not semantic verification.
- Human nodes use configured choices. No input is pending, not failure or approval.
- Terminals have no outgoing routes and imply no automatic Beads status update.

Forks and joins are structural controls, not more plugin kinds. Each fork has distinct branch entries and a unique matching join. Derive branch regions by traversal to that join; reject overlapping sibling regions, cross-branch edges, terminal escapes, and normal routes leaving before the join. Validate nested sections recursively. Loops wholly inside one branch are legal. Rework that changes shared implementation normally occurs after the join, followed by another visit to the fork.

A pure join helper takes supplied branch/round completion facts and returns waiting or the declared continuation. It does not spawn or await work. Results from another round do not count; a pending human branch does not erase a completed sibling. Business acceptance belongs to subsequent prescribed nodes, not the join.

A route can set `max_traversals`, `limit_scope` (`task` or `proposal`), and `on_limit`. The cap is optional and positive. Its default scope follows the source node's declared context. Counters are keyed by route and supplied scope identity; taking another route to the same node does not consume this route's budget. Exhaustion defaults to paused, or selects the explicitly declared handler without resetting the allowance. Handler routes obey parallel-region containment.

A workflow can set `max_runtime_seconds`, `count_human_wait` (default false), and `on_runtime_limit`. This slice validates settings only. It does not implement timers, decide operating-system downtime accounting, or claim to stop active work on expiry. Those execution details belong in the later runner change. Maximum runtime means one workflow clock, not a sum of parallel node durations.

Agent nodes default to `session="fresh"`; `reuse_task` requires task context. Pure normalization never guesses policy from role names. Resuming an interrupted visit is distinct from beginning another visit and is implemented with the harness/session layer later.

Alternative: mandatory node execution counts. Rejected in the interview in favor of optional pathway counts and duration budgets with explicit task/proposal scopes.

### 5. Direct embedding and resource boundary

Embed Monty directly in ADM's Rust process. Source capture, interpreter evaluation, and checked result conversion are ordinary library operations. Do not add a worker executable, subprocess protocol, child supervision, or an isolation-mode switch in this first slice. This preserves the low-startup-cost embedding model and avoids process-management complexity.

Initial defaults: 2 seconds interpreter execution, recursion depth 64, 2 MiB total definition text, and 10 MiB declaration-result size. Interpreter memory is deliberately uncapped: do not install Monty's global allocator or claim that `max_memory` alone enforces anything. Selected skill bundle file bytes have a separate 64 MiB aggregate input-size budget, not a process-memory cap; they are not exposed to Python. Enforce separate graph-size bounds before normalization. Trusted host settings may change finite bounds; Python cannot disable them.

Use Monty's normal interpreter time/recursion checks and report returned errors without accepting a partial graph. These checks are not native-crash containment, a process-wide memory limit, an OS sandbox, or a hard deadline covering parsing/compilation and conversion. Input/output size bounds do not cap temporary Python allocations: ordinary list/string construction can exhaust memory even without packages. OOM, native abort, or an interpreter defect can affect ADM itself; this risk is explicitly accepted for direct embedding without a memory cap. No action-capable host APIs, filesystem mounts, or host environment values are exposed to Python.

The validation CLI can evaluate synchronously before any delivery execution. When a later runner supports loading updates during delivery, keep CPU-bound evaluation off Tokio's asynchronous scheduler threads. A blocking-thread timeout must not be advertised as forcibly terminating that evaluation; future cancellation design must respect the interpreter's actual interruption guarantees.

Pin exact compatible released crate versions and test the required API rather than depending on moving upstream docs or unstable representation internals. The embedding and capability tests belong in the first implementation groups, not a vague investigation deferred until the end.

Alternative: a short-lived Rust subprocess would contain native interpreter crashes and allow process termination, but adds launch, serialization, cleanup, and portability work that may dominate small definition evaluations. It is not selected. Reconsider an optional isolated mode only if evidence or an untrusted-code requirement later justifies it; do not implement both approaches now.

### 6. Library, CLI, and acceptance boundary

Create one Cargo package, `agentic-delivery-manager`, with a reusable library and an `adm` binary. Separate source capture, direct Monty embedding, document conversion, graph validation, pure decisions, diagnostics, and CLI formatting. No Python installation, evaluation worker, or IPC layer is required. Keep Tokio delivery scheduling out of this package slice; the later runner will consume the normalized graph.

Expose `adm factory validate [--project <directory>]`. Use an explicit project directory or the current directory; no ancestor discovery. Report file and logical field/node/route provenance, plus line/column where Monty or a parser supplies it. Semantic diagnostics are deterministic; independent semantic errors can be aggregated. An interpreter error can terminate that workflow's evaluation without a partial success.

Validation must not spawn an evaluation worker or delivery subprocess, call Pi, `bd`, Git mutation commands, a shell, or model/network services, or write the selected repository. Integration test harnesses can launch the CLI under test; the CLI itself performs definition evaluation in-process. Keep fixtures and examples outside this repository's operational `.adm/` location.

### 7. Separate follow-on changes

This change delivers only the loader, graph model, pure semantics, validator, and examples. Do not quietly append the following implementation to its tasks:

1. **Rust/Tokio runner and local state:** actual scheduling, nested execution contexts, timers, cancellation, durable progress, and same-environment restart.
2. **Execution adapters:** Pi first behind a pluggable harness boundary; explicit per-agent skill exposure; commands; human-input interaction; session persistence and transient connection recovery.
3. **Beads coordination:** proposal/task selection, explicit completion, dependency checks, atomic ownership, heartbeats/reclaim, and lightweight execution receipts.
4. **Repository/runtime operations:** common fork revisions, isolated worktrees, explicit integration steps, configuration snapshot updates, foreground controls, and a TUI.

These are follow-on planning areas, not newly created changes or accepted implementation plans. Their exact dependency order and APIs require their own proposals before code.

### 8. Agreed execution contract to preserve in follow-on plans

The following decisions are recorded here so narrowing the first slice does not lose the interview's conclusions. They are not runtime acceptance criteria for this change.

| Area | Agreed behavior |
| --- | --- |
| Work ownership | A proposal is a top-level Beads item; specifications, stories, and tasks can be nested beneath it. Explicit dependencies determine prerequisites; nesting alone is not an ordering rule. |
| Delivery loop | The factory can select a ready task, deliver it, check remaining work, and loop. Sequential task delivery is a pattern, not a restriction. Explicitly configured parallel implementation is permitted. No mandatory `for_each` construct is required. |
| Readiness and status | Distinguish ready work, unfinished but unavailable work, and all relevant work complete. The workflow decides how to handle each. Task/proposal completion occurs only at explicit factory-prescribed steps. |
| Pickup and endpoints | Both explicit selection and automatic pickup are configurable. Delivery may end at whatever endpoint the factory prescribes, not necessarily a PR or merge. |
| Handoffs | Durable repository files and Beads records carry specifications, findings, and other context. No typed output payload/input-binding system is required. |
| Skills | Skill bundles are discovered by convention, but each agent must explicitly list its available skills; omission means none. Availability does not imply invocation or grant extra permissions. Selected skill contents belong to the frozen factory definition. |
| Parallel work | Forks are prescribed; all branches rejoin before leaving the section. Branches start from the same recorded revision. Code-writing branches use isolated worktrees; integration/merge is an explicit user-prescribed step. |
| Pending human input | Other independent branches may finish while one waits. Waiting does not consume more visits or erase completed sibling results. |
| Sessions | New visits use fresh sessions by default; task-local reuse is configurable. Interrupted work resumes its preserved session. Sessions are not reused across unrelated tasks. |
| Agent failures | Transient connection failures are handled automatically by reconnecting/resuming preserved sessions with bounded attempts, not blindly restarting the original instructions. Exact adapter behavior is a later design. |
| Commands | Never automatically retry commands. Users can route by exit outcome or prescribe verification/debugging agents and human input. A zero exit is not universal evidence of business success. |
| Limits | Optional pathway counts and runtime budgets are user-configurable. Rework limits normally scope to a task, with proposal scope expressible. Human waiting does not count by default. Exhaustion pauses by default with configurable handling. |
| Frozen configuration | One proposal workflow execution keeps its resolved configuration unless explicitly updated. Queued updates apply after the current task completes and before the next task starts. |
| Forced updates | Stop scheduling, attempt to stop active work, and preserve/account for existing changes and uncertainty. Present and confirm the continuation/rework plan before proceeding. Do not hot-edit running actions. Completed tasks remain complete unless explicitly reopened. |
| Claim scope | Only one active delivery owns a proposal; task claims exist underneath it. Claims must prevent duplicate selection and support expiry after missed renewals. |
| Lost ownership | Stop starting work and attempt to stop active agents/commands before continuing without valid ownership. Already-triggered external effects cannot be undone merely by cancellation. |
| Abandoned work | Expired claims must be reclaimed so work becomes available again. No cross-environment restoration of sessions or the old workflow is required. A replacement starts a fresh attempt using surviving evidence. |
| Durable history | ADM automatically records lightweight progress, node/attempt results, and relevant commit references in Beads so replacement attempts can use them. Only published Git changes and accessible durable records survive loss of the environment. |
| No recovery DSL | Workflows neither require nor define special recovery paths. Standard ADM bookkeeping/context preparation and the normal prescribed workflow handle replacement attempts. Automatic inspection is preferable to mandatory human intervention. Uncertain external effects remain a real limitation. |
| Local restart | Restarting ADM in the same surviving environment restores saved workflow progress, sessions, and ownership where still valid, rather than blindly repeating completed commands. |
| Process model | Foreground delivery with TUI or headless mode. TUI exit requests a confirmed graceful stop. No built-in detached worker/service lifecycle initially; external supervision is possible. |
| Definition evaluation | Monty is embedded directly in ADM. Definition evaluation creates a Rust graph; it neither starts a worker subprocess nor schedules delivery in Python. |
| Project delivery | Use OpenSpec to develop ADM; this is not a dependency imposed on factories operated by its users. |

### 9. Evidence and limits of the research

Official [Monty Rust embedding documentation](https://github.com/pydantic/monty/blob/main/docs/quickstart/rust.md), [resource limits](https://github.com/pydantic/monty/blob/main/docs/resource-limits.md), and [security model](https://github.com/pydantic/monty/blob/main/docs/security.md) support a Rust-hosted definition frontend. Monty is a Python subset, not a general CPython/pip installation. It is not a graph extractor, scheduler, or durable workflow journal. API details must be verified against the pinned release during implementation.

The Beads source inspection was upstream-only; no local `bd` executable was available. Inspected source includes atomic claims, heartbeats/TTL, and explicit reclaim, but expiry alone does not reopen a task. Lease data is node-local and does not establish distributed fencing of external effects. A later Beads proposal must select a supported version and topology, verify reclaim/ownership semantics, and avoid promising cross-environment guarantees from those findings alone.

## Risks / Trade-offs

- [Executable definitions increase validation complexity] → Narrow pure declaration API, captured helper sources from a bounded discovery root, strict conversion, finite budgets, and no delivery callbacks.
- [Monty APIs or sandbox guarantees are overstated] → Pin released versions, exercise exact required APIs, and document language isolation versus OS isolation.
- [In-process interpreter failure or allocation exhausts ADM memory] → Keep memory uncapped as agreed, use time/recursion/input/result bounds and narrow capabilities, and explicitly document that neither OOM nor native crashes are contained. Do not promise a hard process deadline.
- [A future runner accidentally depends on Python continuations] → Accept only inert normalized Rust data and test that no interpreter state survives loading.
- [Structured parallelism is mistaken for arbitrary graph jumps] → Reject branch escapes/crossings and document the join-before-rework pattern.
- [Context annotations look like implemented Beads task binding] → Validate annotations only here; require a separate task-context contract in the runner/Beads proposals.
- [Harness defaults expose unlisted skills] → Preserve exact per-agent availability in the resolved factory and require adapter tests that ambient or other agents' skills do not leak into it.
- [A durable receipt is mistaken for exactly-once execution] → Record evidence and uncertainty; do not infer safe replay of arbitrary external operations.
- [The first change grows into the whole delivery product] → Keep execution and integration work outside the tracked tasks below.

## Migration Plan

No deployed schema or application needs migration. Replace the obsolete planning examples, then implement the versioned definition boundary and validate fixtures. Do not initialize or rewrite users' repositories automatically. Introducing the loader must not create Beads databases, start delivery, or turn the project into its own active factory. The new graph/API stays experimental until reviewed examples and contract tests pass.
