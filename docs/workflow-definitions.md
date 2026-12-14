# Python workflow definitions

ADM embeds `monty = 1.5.0` and `monty-types = 1.5.0` directly in Rust (MSRV 1.96). No CPython, pip environment, evaluation subprocess, or Python scheduler is used.

## Language boundary

Workflow files construct data. They can use literals, lists/dictionaries, ordinary functions, and captured local helper modules. The final expression must produce one workflow declaration. A function or coroutine itself is not a declaration.

The released embedding API is exercised by `tests/monty_compatibility.rs`, including this ordinary-function example:

```python
# Compatibility example: final-expression evaluation, not a full workflow.
def twice(n):
    return n * 2

twice(21)
```

Captured modules are supplied by ADM, not imported from host Python:

```python
# Compatibility example, with a captured lib/helpers.py defining label().
from lib.helpers import label
{"id": label()}
```

The compatibility tests also exercise a supplied `adm` module returning inert dictionary/list data, unavailable host operations, live-result rejection, and an endless interpreter loop hitting its time budget.

The production frontend prechecks workflow and helper syntax using the same released Ruff parser version as Monty. Imports are limited to `adm` and discovered `lib` modules; relative imports stay inside helper packages. Dynamic `eval`/`exec`/imports, class definitions, reflective namespace/type/dunder-attribute access, async functions, and live generator results are not part of this declaration API. Monty's host clock, sleep, and random-entropy policies delegate to the rejecting host rather than silently reading system values. Diagnostic `print()` output is disabled so it cannot impersonate validator output.

Actual delivery loops must be routes in the returned graph. A Python loop during definition loading only constructs static declarations. Runtime concurrency, joins, execution, and cancellation belong to the Rust/Tokio runner, not definition Python.

## Capabilities and limits

Only the declaration API and captured helper modules are available to workflow definitions. No host filesystem, environment, network, Beads, shell, harness, or delivery callbacks are supplied. Skill scripts are captured resources, never imports or actions during validation.

Interpreter memory is **uncapped by agreement**; ADM does not install a global allocator or pretend `max_memory` enforces a limit on its own. Basic Python lists and strings can exhaust memory without any package or host access. Time, recursion, source-size, and result-size checks do not prevent all temporary allocations or contain native crashes.

The initial host defaults are two seconds of interpreter execution, recursion depth 64, 2 MiB of definition text, 10 MiB of declaration-result data, 1,000 import suspensions, and declaration-value depth 128. Result conversion accepts only plain dictionaries with string keys, lists, strings, signed 64-bit integers, booleans, and null; live values and cycles/depth overflow are rejected. Graph-size bounds are 10,000 nodes and 50,000 routes. These are definition-loading limits, not proposal delivery timeouts. There is no hard process-isolation or compilation-deadline guarantee.

## Declaration API

```python
from adm import workflow, agent, command, issue, human, terminal, fork, join, route
```

| Builder | Arguments and meaning |
| --- | --- |
| `workflow` | `id`, `entry`, `nodes`, `routes`; optional `max_runtime_seconds`, `count_human_wait=False`, `on_runtime_limit` |
| `agent` | Node `id`, agent-definition ID, nonempty `outcomes`; optional `context="proposal"`, `session="fresh"` |
| `command` | Node `id`, nonempty literal `argv`; optional context |
| `issue` (version 2) | Node `id`, named `tracker`, `operation`; optional `target`, `arguments` or `request_file`, `result_file`, and context |
| `human` | Node `id`, question, mapping of named choices to labels; optional context |
| `terminal` | Node `id`, label, result (`succeeded`, `failed`, or `blocked`) |
| `fork` | Control ID, distinct branch entry IDs, matching join ID |
| `join` | Control ID, owning fork ID, next node ID |
| `route` | Source ID, outcome name, destination ID; optional `max_traversals`, `limit_scope`, `on_limit` |

`context` is `proposal` or `task`. These are annotations for the runner's explicit context/binding ports, not live issue queries or generic node-output bindings. Each agent node inherits its referenced agent's exact skill availability. Fresh sessions are the default for new visits; explicit `reuse_task` requires task context. Interrupted-session recovery is not implemented by this validator.

Commands declare three mechanical outcomes: `exited_zero`, `exited_nonzero`, and `launch_error`. Every outcome needs one route. The user may send both exit outcomes to a verification agent. No retry policy is accepted; repeat a command only through a declared route. A zero exit does not universally verify business success.

Version-2 `issue` nodes are inert first-class tracker declarations, not command
wrappers. Their fixed outcomes are `succeeded`, `not_found`, `unsupported`,
`conflict`, and `failed`, plus `empty` for collection operations. Every applicable
outcome has a route. Structured input schemas, explicit context selectors, and
repository-file declarations are validated without contacting trackers. The
[issue-operation guide](issue-tracker-operations.md) documents exact schemas and
native limitations and explicit adapter composition. All six providers pass fake
conformance and integrated checks; declaring a node neither selects an executor
nor makes agent-side tracker tools available. Unknown effects require evidence,
not an invented `failed` outcome or automatic replay.

Human nodes use the factory author's question and named choices, not a fixed approval vocabulary. No supplied human choice is pending. Completed agent outcomes must match exactly; missing or unknown values are errors. Terminal results imply no automatic Beads updates, PR, or merge.

## Parallel sections and loops

Forks and joins are graph controls, not Python async work. A join requires all branches of its own parallel round. Old receipts cannot satisfy a new round. Pending human input does not erase completed sibling facts.

Branches may contain loops and nested parallel sections, but cannot cross into siblings, enter from outside the fork, or leave/terminate the containing workflow before their join. The workflow entry cannot start at a join or inside a branch, including a nested fork that requires an outer fork. Rework affecting the common implementation belongs after the join, followed by another parallel round. A global runtime-limit handler is an exceptional continuation for the runner to coordinate after stopping active work; it is not an ordinary branch escape. Like the workflow entry, it must start outside all branch regions and cannot target a join without its owning round.

All instantiated nodes must be reachable, references must exist, and nonterminal nodes need a possible path to completion. Cycles do not require caps. Runtime task selection is represented by graph routes; the example loops from `record_task` back to `pick_task` and distinguishes ready/waiting/complete outcomes.

## Limits and pure decisions

A pathway cap counts **taking that route**, not every visit to its destination. A cap must be positive. Its default scope follows the source node's context; explicit task or proposal scope is supported. A limit scope/handler without a cap is rejected. Exhaustion pauses by default or selects the declared handler without consuming/resetting the exhausted allowance.

Duration settings must be positive and default to excluding human waiting. They describe one workflow clock, not summed concurrent durations. The [runner's clock policy](delivery-runner.md#clock-modes-and-effective-stops) handles process downtime and explicit pause accounting; the validator only stores/checks these settings.

The library's `decisions` module has no I/O: `resolve_outcome`, `command_outcome`, `join_decision`, and `TraversalCounts::take` use supplied completion facts and identities. Counters distinguish run, workflow, route, scope, and task/proposal identity. These helpers do not schedule, claim, launch, or wait for real work.

## Examples and coverage

See [`examples/proposal-factory`](https://github.com/friendly-business-machines/agentic-delivery-manager/tree/main/examples/proposal-factory) for a validated Python workflow with helper imports, an ordinary task loop, parallel tests/review, explicit integration/status nodes, human choices, selected skills, and scoped rework limits. Its checked `expected.json` records graph/availability contract facts; it does not claim delivery actually ran.

[Definition coverage](scenario-coverage.md) maps the original first-slice scenarios.
The [runner](delivery-runner.md) and [first-class issue integrations](issue-tracker-operations.md)
are now separate implemented library capabilities; see the
[65-scenario issue inventory](issue-scenario-coverage.md) and
[verification boundaries](issue-verification.md). The explicit [Pi/command/human adapter library](execution-adapters.md) is also
implemented; production frontends, distributed claims, repository worktrees,
configuration-update commands and the TUI remain separate work. Workflows need no recovery entrypoint, mandatory
merge, or issue-closing endpoint. Explicit qualified issue bindings and contained
repository files support handoffs, not automatic query-to-task selection or a
generic node-output expression language.
