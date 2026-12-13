# delivery-execution Specification

## Purpose

Advance frozen workflow graphs through prescribed execution, parallel rounds, waiting states, and limits without returning delivery control to the definition interpreter.

## Requirements

### Requirement: Frozen graph execution
The runner SHALL execute an explicitly selected, validated workflow from a frozen resolved factory. It SHALL reject an invalid graph or unknown workflow before dispatch. Execution and restart SHALL NOT evaluate Python, rediscover sources, or accept adapter-created nodes or routes.

#### Scenario: Execute without source evaluation
- **WHEN** a frozen factory is supplied and its original Python sources are unavailable
- **THEN** the runner advances the selected graph without invoking the definition interpreter

#### Scenario: Invalid execution request
- **WHEN** the requested workflow is missing or its graph is invalid
- **THEN** the runner rejects the request before dispatching a node

### Requirement: Explicit execution identities and contexts
Each run, token, node visit, and parallel round SHALL have a stable identity. A new node visit SHALL receive a new visit identity; resuming an interrupted visit SHALL retain its identity. Task-context visits SHALL require an explicitly supplied task identity. Contexts SHALL be immutable during a visit and isolated between parallel tokens.

#### Scenario: Rework creates a new visit
- **WHEN** a declared rework route returns to a previously completed node
- **THEN** a new visit is created without overwriting the prior visit or its receipt

#### Scenario: Missing task binding
- **WHEN** a task-context activation lacks a supplied task identity
- **THEN** it waits for context without dispatching or guessing a task from agent text or role names

#### Scenario: Different branch tasks
- **WHEN** coordination supplies different task identities to two parallel tokens
- **THEN** each visit uses its own task identity and changing one token does not change its sibling

### Requirement: Declared outcome advancement
The runner SHALL advance only along the route for an accepted declared outcome. Command results SHALL map to the existing mechanical outcomes. Unknown outcomes, conflicting completions, and events for an unrelated visit SHALL NOT advance the graph. A repeated receipt SHALL NOT repeat its transition or consume another traversal.

#### Scenario: Command exit is mechanical
- **WHEN** a fake command returns zero, a nonzero exit code, or a launch error
- **THEN** the corresponding declared route is selected without automatic retry or inferred business success

#### Scenario: Invalid completion
- **WHEN** a completion names an undeclared outcome or the wrong active visit
- **THEN** it is rejected without taking a fallback route

#### Scenario: Duplicate completion
- **WHEN** an already accepted completion is delivered again
- **THEN** its route and traversal counter remain applied exactly once

### Requirement: Structured concurrent rounds
Each fork visit SHALL create a new round containing all prescribed branches. Independent branches SHALL be eligible for concurrent execution. A join SHALL release its continuation once only after every branch of that round arrives. Nested rounds SHALL retain their owning ancestry; stale or foreign branch results SHALL NOT satisfy a join.

#### Scenario: Independent branches progress concurrently
- **WHEN** two branches are ready and execution capacity is available
- **THEN** both can start without waiting for the first branch to finish

#### Scenario: Nested rounds rejoin
- **WHEN** a branch contains a nested fork and join
- **THEN** the nested section completes before that branch can satisfy the outer join

#### Scenario: Old round result
- **WHEN** a result from an earlier rework round arrives during a later round
- **THEN** it cannot complete a branch or release the later join

### Requirement: Durable human waiting
A human activation SHALL create a stable pending question with its configured choices. Absence of a choice SHALL NOT complete the visit. A supplied choice SHALL identify the pending question and visit and match a declared choice. Waiting SHALL preserve completed sibling facts and SHALL NOT prevent independent branches from finishing.

#### Scenario: A sibling finishes during human waiting
- **WHEN** one branch awaits a human choice and another completes
- **THEN** the completed branch is retained while the join remains waiting

#### Scenario: Choice for an obsolete question
- **WHEN** a choice refers to an earlier visit or an undeclared choice
- **THEN** it is rejected without answering the current question

### Requirement: Session policy propagation
Agent dispatch SHALL carry its configured session policy and explicit available skills. A fresh-policy new visit SHALL request a new session. Task reuse SHALL be restricted to the same run, task, agent, and nonconflicting execution lineage. Restarting an unfinished visit SHALL request reconciliation of its preserved operation and session rather than a fresh visit.

#### Scenario: Fresh visit after rework
- **WHEN** an agent with the default policy is visited again through a loop
- **THEN** its new dispatch requests a fresh session rather than reusing the prior visit's session

#### Scenario: Task-local reuse isolation
- **WHEN** reuse is configured and unrelated tasks or concurrent sibling lineages invoke the same agent
- **THEN** they do not share a mutable session, while sequential visits in the same task and lineage may reuse one

### Requirement: Persistent scoped traversal limits
Taking a capped route SHALL use its configured task or proposal counter. Reopening a run SHALL NOT replenish its allowance. Exhaustion SHALL pause the run unless the route declares a handler; taking that handler SHALL NOT increment or reset the exhausted route's counter. A paused exhausted route SHALL NOT be traversed merely because the run is resumed.

#### Scenario: Fourth traversal after restart
- **WHEN** a route capped at three has three committed traversals and the run is reopened
- **THEN** a fourth traversal is denied with the exhausted allowance preserved

#### Scenario: Task and proposal allowances
- **WHEN** two tasks use a task-scoped route or a proposal-scoped route
- **THEN** task scope keeps separate allowances and proposal scope shares its allowance across the tasks

#### Scenario: Exhaustion handler preserves the counter
- **WHEN** a route's allowance is exhausted and it has an explicit handler
- **THEN** the handler is selected without resetting the allowance or counting a denied traversal

### Requirement: Workflow runtime accounting
Runtime SHALL be one accumulated workflow duration, not summed branch durations. With human waiting excluded, human-only waiting SHALL suspend accounting, but active nonhuman work in any branch SHALL continue it. When `count_human_wait` is true, human-only waiting SHALL count. Effective administrative pauses and ADM downtime SHALL NOT count.

#### Scenario: Human-only waiting is excluded by default
- **WHEN** every unfinished branch awaits human input and human waiting is excluded
- **THEN** advancing the clock does not increase consumed workflow runtime

#### Scenario: Human waiting overlaps other work
- **WHEN** a human branch waits while another branch performs nonhuman work for ten seconds
- **THEN** the workflow consumes ten seconds, neither zero seconds nor a sum of branch durations

#### Scenario: Human waiting is explicitly included
- **WHEN** the workflow includes human waiting and only human questions remain pending
- **THEN** that waiting increases consumed runtime until another stop condition becomes effective

#### Scenario: Administrative pause and downtime
- **WHEN** a run is durably paused or ADM is stopped and later resumes
- **THEN** the excluded interval does not increase its preserved consumed runtime

### Requirement: Coordinated runtime expiry
Runtime exhaustion SHALL latch once, stop normal dispatch, and request cancellation of unfinished work. The runner SHALL wait for confirmed quiescence before pausing or entering its optional runtime handler. An administrative hold SHALL prevent handler dispatch. Handler execution SHALL NOT reset the budget or retrigger the same expiry. Late results SHALL NOT reactivate abandoned rounds.

#### Scenario: Runtime expiry has no handler
- **WHEN** the budget expires without an explicit handler
- **THEN** the runner stops normal dispatch and becomes paused only after active work is reconciled as quiescent

#### Scenario: Exceptional handler waits for cancellation
- **WHEN** the budget expires during parallel work and a handler exists
- **THEN** the handler starts once after quiescence, outside the abandoned parallel rounds, and the exhaustion latch remains set

#### Scenario: Late result after runtime expiry
- **WHEN** an abandoned branch produces a late result while the runtime handler is active
- **THEN** it cannot release the old join or start a normal continuation

#### Scenario: Expiry during an administrative stop
- **WHEN** runtime expires while an administrative pause request is waiting for cancellation
- **THEN** exhaustion is retained but the runtime handler does not dispatch until quiescence and an explicit administrative resume

### Requirement: Honest suspension and shutdown
A pause or shutdown request SHALL stop new dispatch immediately and preserve progress while unfinished operations are suspended or reconciled. A run SHALL NOT be reported durably paused while work may still be active. Cancellation delay SHALL remain chargeable nonhuman work until quiescence. Resume SHALL preserve completed visits and suspended operation identities.

#### Scenario: Pause acknowledgement is delayed
- **WHEN** a fake adapter has not acknowledged suspension of an active operation
- **THEN** status reports stopping or reconciliation required rather than a completed pause, and cancellation delay still counts

#### Scenario: Resume a partially completed fork
- **WHEN** one branch is complete and another is suspended before a graceful stop
- **THEN** resume retains the completed receipt and reconciles only the unfinished branch without starting a new round

### Requirement: Bounded adapter-driven execution
The runner SHALL use injected execution, context, and time boundaries with a positive bound on in-flight operations. Live work SHALL require explicitly selected, preflighted adapters; fake execution adapters and simulated human inputs SHALL remain side-effect-free. Validation SHALL remain separate and side-effect-free. Adapter selection SHALL NOT implicitly enable Beads integration, Git mutations, production proposal delivery, or background delivery services.

#### Scenario: Execution capacity is bounded
- **WHEN** a fork has more ready operations than the configured capacity
- **THEN** dispatch respects that capacity without dropping ready branches or blocking completion processing

#### Scenario: Fakes cannot launch delivery side effects
- **WHEN** a fake-driven workflow declares commands and agents with selected skill scripts
- **THEN** only fake operations are recorded and no command, script, harness, Beads, Git mutation, or network action is invoked

#### Scenario: Explicit live execution remains bounded
- **WHEN** a caller explicitly provides conformant Pi and command adapters to execute a frozen workflow
- **THEN** the same runner applies its capacity, persist-before-dispatch, stop, limit and receipt rules without delegating workflow scheduling to a harness

#### Scenario: Validation with live adapters installed
- **WHEN** factory validation runs on a host with live harness executables, credentials and adapter configuration
- **THEN** it neither probes those executables nor constructs adapters, opens execution journals, prompts agents, executes commands, or requests human input

### Requirement: Explicit durable completion
A run SHALL complete only at a declared terminal reached through normal joined control flow or its runtime-handler path. It SHALL retain the declared terminal result without inferring merges or issue updates. A completed run SHALL NOT restart visits or change its result when reopened or when late events arrive.

#### Scenario: Terminal-only workflow
- **WHEN** the selected graph's entry is its terminal
- **THEN** the runner commits that result without dispatching an adapter operation

#### Scenario: Completed run stays complete
- **WHEN** a completed run is reopened or receives a late event
- **THEN** its terminal result and completed visits remain unchanged without implicit Beads or Git actions
