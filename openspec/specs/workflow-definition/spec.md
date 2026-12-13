# workflow-definition Specification

## Purpose

Define a data-only workflow contract for prescribed Rust/Tokio execution, including named branches, structured parallel sections, task loops, and configurable limits.

The requirements below concern definitions, validation, and pure decisions over supplied data. They do not require launching nodes, scheduling Tokio tasks, querying Beads, or implementing durable runs in this change.

## Requirements

### Requirement: Rust-owned prescribed graph
Each workflow SHALL declare an ID, an entry node, nodes, and explicit routes. Normalization SHALL produce Rust data rather than Python callbacks or continuations. Delivery control flow SHALL be fully represented by that graph; agents SHALL NOT add nodes or routes. Python loops used during construction SHALL NOT substitute for runtime delivery loops.

#### Scenario: Runtime task-delivery loop
- **WHEN** a definition routes task selection to delivery and then back to task selection
- **THEN** validation preserves that cycle without selecting tasks or iterating over live Beads data

### Requirement: Graph integrity
Validation SHALL reject duplicate IDs, nonexistent entry or destination nodes, unreachable instantiated nodes, and nonterminal nodes without a possible route to completion. Cycles SHALL be accepted when structurally valid. Optional limits SHALL NOT be required merely because a cycle exists.

#### Scenario: Rework without a mandatory cap
- **WHEN** implementation and review form a valid cycle with a path to a terminal but no traversal limit
- **THEN** validation accepts the graph

#### Scenario: Dangling route
- **WHEN** a route targets an undefined node
- **THEN** validation identifies the workflow, source node, and route

### Requirement: Named-outcome routes
Every executable nonterminal node SHALL have a nonempty set of named outcomes and exactly one declared destination per outcome. Outcome names SHALL be nonempty literal strings matched exactly. Missing or undeclared completed outcomes SHALL produce a pure decision error, not a fallback route. Runtime expressions and Python predicates SHALL NOT determine delivery routing.

#### Scenario: Review requests changes
- **WHEN** supplied review completion is `needs_changes` and its route targets implementation
- **THEN** pure route resolution selects only that declared destination

#### Scenario: Unknown completion
- **WHEN** supplied agent completion names an outcome not declared on its node
- **THEN** pure route resolution rejects it rather than interpreting response text

### Requirement: Agent references and session policy
An agent node SHALL reference a declared agent and declare its permitted outcomes. Its session policy SHALL default to `fresh`, with explicit `reuse_task` permitted only in task context. The policy SHALL describe new node visits, not interrupted-session recovery. Validation SHALL NOT infer policy from role names or require an installed harness.

#### Scenario: Fresh default
- **WHEN** an agent node omits its session policy
- **THEN** normalization records `fresh` even if its agent is named `developer`

#### Scenario: Explicit task-session reuse
- **WHEN** a task-context node explicitly selects `reuse_task`
- **THEN** validation preserves that setting without opening or resuming a session

### Requirement: Mechanical command outcomes
A command node SHALL declare a nonempty literal `argv` list with a nonempty executable first. Its mechanical outcomes SHALL be `exited_zero`, `exited_nonzero`, and `launch_error`; all SHALL have explicit routes. Definitions SHALL NOT enable automatic command retries. A zero exit SHALL NOT itself mean the intended business operation succeeded.

#### Scenario: Optional verification after any exit
- **WHEN** both exit outcomes route to a verification agent and launch error routes to human input
- **THEN** validation accepts the graph without inserting verification or retry steps

#### Scenario: Supplied process result
- **WHEN** a pure normalization helper receives zero, a nonzero exit code, or a launch error
- **THEN** it selects the corresponding mechanical outcome without executing a command

#### Scenario: Command retry policy
- **WHEN** a command declares an automatic retry policy
- **THEN** validation rejects it; repetition requires a declared workflow route

### Requirement: Configurable human input
A human-input node SHALL declare a nonempty question and a nonempty mapping of user-chosen outcome names to nonempty choice labels. Every choice SHALL have a route. Approval/rejection SHALL be one possible configuration, not a fixed vocabulary. Absent input SHALL be pending, not a completed outcome or implicit approval.

#### Scenario: Debugging choices
- **WHEN** a node offers `retry`, `debug`, and `stop` choices with declared destinations
- **THEN** validation accepts those choices without restricting them to approval/rejection

#### Scenario: No decision yet
- **WHEN** pure decision evaluation receives no human selection
- **THEN** it returns pending without choosing a route

### Requirement: Explicit parallel controls
A fork SHALL identify at least two distinct branch entries and one matching join. A join SHALL identify its owning fork and one declared continuation. Fork/join constructs SHALL be control structures, not custom execution plugins or Python concurrency. The normalized graph SHALL preserve all branches for later Rust/Tokio scheduling.

#### Scenario: Concurrent tests and review
- **WHEN** a fork declares test and review branches and a matching join
- **THEN** validation preserves both branches without starting either one

#### Scenario: Ambiguous join
- **WHEN** a join names a different fork or a fork has no matching join
- **THEN** validation rejects the parallel section

### Requirement: Structured branch containment
All branches of a parallel section SHALL rejoin before normal execution leaves that section. Branches SHALL NOT cross into sibling branches or terminate the containing workflow before joining. Nested parallel sections and loops confined within a branch SHALL be supported. Limit-handler routes SHALL obey the same containment rules.

#### Scenario: Branch escapes during rework
- **WHEN** review routes directly outside its parallel section while a sibling can still run
- **THEN** validation rejects that escape and identifies the offending route

#### Scenario: Rework after joining
- **WHEN** both branches route to their join and the continuation can route back to implementation
- **THEN** validation accepts the new parallel round as an explicit graph cycle

### Requirement: All-branch join decisions
Pure join evaluation SHALL require completion of every branch launched for the supplied parallel-round identity. Results from an earlier round SHALL NOT satisfy a later join. A pending human-input branch SHALL remain incomplete without erasing completed sibling results. The join SHALL coordinate completion, not infer business approval from branch completion.

#### Scenario: One branch waits for input
- **WHEN** tests are complete but a sibling human-input branch is pending
- **THEN** the supplied join state remains waiting and retains the test completion

#### Scenario: Old results after rework
- **WHEN** completion records belong to a previous fork round
- **THEN** pure join evaluation does not count them toward the current round

### Requirement: Scoped pathway-traversal limits
A route SHALL optionally specify a positive integer maximum traversal count and a `task` or `proposal` counter scope. Task-context routes SHALL default their configured limits to task scope; other routes SHALL default to proposal scope. No cap SHALL be mandatory. Pure evaluation SHALL count taking that route, not entering its destination by another route.

#### Scenario: Three rework traversals
- **WHEN** a route capped at three has already been traversed three times in the supplied scope
- **THEN** a fourth traversal is denied without counting the initial implementation as a rework

#### Scenario: Separate task budgets
- **WHEN** task A used its allowance and task B has a different supplied identity
- **THEN** pure limit evaluation uses B's counter unless proposal scope was explicitly configured

#### Scenario: Invalid configured limit
- **WHEN** a traversal cap is zero, negative, or not an integer
- **THEN** validation rejects it

### Requirement: Optional runtime budget settings
A workflow SHALL optionally declare a positive maximum duration and whether human waiting counts toward it. Human waiting SHALL be excluded by default. The definition SHALL express one workflow duration, not the sum of concurrent node durations. This change SHALL validate settings without implementing clocks or expiry of running work.

#### Scenario: Default waiting policy
- **WHEN** a workflow sets a duration but omits the human-wait setting
- **THEN** normalization records that human waiting does not count

#### Scenario: Explicit elapsed-time policy
- **WHEN** the definition explicitly includes human waiting
- **THEN** normalization preserves that choice without starting a timer

### Requirement: Explicit limit handling
A configured pathway limit SHALL default to a paused decision on exhaustion and optionally name a limit-handler destination. A workflow runtime limit SHALL support the same default and optional handler reference. Handler destinations SHALL exist. Pure decisions SHALL NOT silently reset counters, traverse an exhausted route, or report success.

#### Scenario: Rework allowance exhausted
- **WHEN** the next supplied rework traversal would exceed its cap and no handler is configured
- **THEN** the pure decision is paused with the exhausted limit identified

#### Scenario: Declared handler
- **WHEN** a structurally valid limit handler points to a human-input node
- **THEN** validation preserves it as an explicit alternative without requesting input

### Requirement: Explicit completion and durable handoff conventions
A terminal SHALL declare a nonempty label and a result of `succeeded`, `failed`, or `blocked`, without outgoing routes or executable fields. A successful terminal SHALL NOT imply a PR, merge, or issue-tracker status update. Repository files and selected issue-tracker records SHALL be the cross-node handoff convention; the schema SHALL NOT introduce node output payloads or input-binding expressions.

#### Scenario: Factory-defined delivery endpoint
- **WHEN** a factory ends after its own chosen artifact, approval, or integration steps
- **THEN** structural validation does not impose a built-in merge or issue-closing step

#### Scenario: No hidden recovery workflow
- **WHEN** a valid definition contains no recovery entrypoint
- **THEN** validation does not require or generate one

### Requirement: First-class inert issue-operation declarations
A version-2 workflow SHALL support issue-operation nodes declaring an ID, named tracker, operation, inputs, and execution context. They SHALL normalize into owned graph data, not command argv or interpreter callbacks. Existing agent, command, human, fork/join, and route behavior SHALL remain unchanged.

#### Scenario: Direct tracker operation in a graph
- **WHEN** a workflow declares an issue comment step
- **THEN** validation produces an issue-operation node without generating a shell command or nested ADM CLI invocation

#### Scenario: Issue operations in version 1
- **WHEN** a version-1 factory declares an issue-operation node
- **THEN** validation rejects the unsupported feature with a version-2 requirement rather than changing version-1 semantics

### Requirement: Explicit issue input sources
An issue node SHALL declare either inline argument data or one repository request-file source, with an optional explicit target selector. Target selectors SHALL support qualified literal references and explicitly bound current-task/current-proposal issue references. Inputs SHALL NOT evaluate Python, shell expressions, arbitrary templates, or references to another node's output.

#### Scenario: Dynamic request-file data
- **WHEN** a node declares a request file whose content will be supplied during execution
- **THEN** offline validation checks the source declaration without opening the runtime file or requiring its contents to exist

#### Scenario: Task selector in proposal context
- **WHEN** an issue node declares a current-task target but does not declare task context
- **THEN** validation rejects the inconsistent selector rather than introducing implicit task selection

#### Scenario: General output expression is rejected
- **WHEN** an issue argument declares an expression selecting a value from another node's output
- **THEN** validation rejects it rather than introducing a generic node-output binding language

### Requirement: Structured issue-operation outcomes
Issue nodes SHALL use the fixed outcomes succeeded, not_found, unsupported, conflict, and failed, plus empty for collection operations. Every applicable outcome SHALL have one route. Failed SHALL identify a definitive unsuccessful operation; possibly applied or partially applied mutations SHALL require reconciliation instead of producing a routable failure or retry.

#### Scenario: Capability-specific workflow branch
- **WHEN** a relationship step returns unsupported and its declared route leads to human input
- **THEN** pure route resolution selects that route without changing the operation into a comment or command

#### Scenario: Missing issue outcome route
- **WHEN** an issue node omits a route for an applicable fixed outcome
- **THEN** graph validation identifies the missing outcome

#### Scenario: Uncertain write has no automatic failure route
- **WHEN** a mutation may have applied but its result cannot be established
- **THEN** the runner does not fabricate failed or take any issue-node route

### Requirement: Explicit issue result artifacts
An issue node SHALL optionally declare a repository result artifact using only documented run/token/visit path substitutions. Publication SHALL remain a file handoff, not a node-output binding. Unsafe paths and write collisions SHALL be rejected. Declared result artifacts SHALL become available before successor dispatch after a confirmed operation result.

#### Scenario: Agent reads a query result
- **WHEN** an issue query declares a result artifact and its successor is an agent
- **THEN** the result is published as a visit-attributed repository file before that agent can start

#### Scenario: Artifact path escapes the workspace
- **WHEN** a declared result path is absolute, traverses outside the workspace, or resolves through an escaping symlink
- **THEN** the path is rejected without writing outside the workspace
