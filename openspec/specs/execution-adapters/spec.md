# execution-adapters Specification

## Purpose

Connect the durable runner to explicitly authorized external work while preserving immutable visit identities, prescribed outcomes, bounded resources, and honest lifecycle evidence.

## Requirements

### Requirement: Explicit live adapter selection
Live execution SHALL require an explicitly constructed adapter registry and launch configuration. Fakes SHALL remain inert. A requested but unimplemented harness SHALL report unavailable without falling back to another harness or executing an arbitrary command. Structural factory validation SHALL remain independent of adapter availability.

#### Scenario: Pending harness target
- **WHEN** a live caller selects a Claude Code agent but only the Pi adapter is registered
- **THEN** execution is refused with the missing adapter identified and no Pi fallback or command launch occurs

#### Scenario: Fake use after live adapters exist
- **WHEN** an existing fake-driven run declares a real executable and a Pi agent
- **THEN** it records only fake operations without launching either executable

### Requirement: Whole workflow execution preflight
Before the first live node dispatch, execution SHALL check every executable node in the selected frozen workflow against configured adapters, supported version and protocol profiles, explicit working-directory and authority bindings, credential readiness, and required skill and lifecycle capabilities. Missing or incompatible prerequisites SHALL block all live dispatch without installing, logging in, or updating software.

#### Scenario: An unsupported later branch
- **WHEN** the entry node is supported but a later branch or runtime handler requires an unavailable adapter
- **THEN** preflight reports that requirement before any workflow operation starts

#### Scenario: Prerequisite changes after preflight
- **WHEN** an executable, bound directory, policy, or protocol identity changes before an operation starts
- **THEN** the operation is refused or revalidated before effects rather than using stale approval

### Requirement: Immutable attributed requests
Operations SHALL retain immutable run/operation/visit/node/session, context, lineage, outcomes and launch bindings across valid epoch replacement. Changed payloads and stale deliveries SHALL NOT authorize effects or progress. Inspection/stop SHALL carry the controller epoch and bind the native generation before queueing or deferral; stale controls SHALL NOT act on a newer continuation.

#### Scenario: Changed context on reattachment
- **WHEN** a replacement controller supplies a different task, selected skill set, outcome set, or launch profile for an existing operation
- **THEN** reattachment fails without issuing a new prompt or command

#### Scenario: Stale completion channel
- **WHEN** a previous controller delivers a completion after ownership passes to a new epoch
- **THEN** it cannot alter current progress or consume a route allowance

#### Scenario: Stale control across controller replacement
- **WHEN** an inspection or stop from an older controller epoch reaches a retained service after ownership changes
- **THEN** it is rejected before acting on the current native execution, not merely when its result or journal write is processed

#### Scenario: Delayed stop after continuation
- **WHEN** a stop is constructed for one native generation but runs after an authorized continuation binds a new generation of the same workflow operation
- **THEN** it addresses only the original generation or fails stale, without stopping the continuation

### Requirement: Attributable declared agent completion
Agent completion SHALL require a bounded structured result attributed to the operation and visit and naming exactly one declared outcome. Acceptance or generic harness success SHALL NOT imply that outcome. Malformed, foreign, ambiguous, or undeclared results SHALL block advancement without guessed routes or automatic prompt replay. Completion SHALL wait for the supported profile's operation-wide terminal evidence.

#### Scenario: Valid result before settlement
- **WHEN** an agent emits the correct result envelope while operation-owned work remains active
- **THEN** no completion is released until attributable terminal and quiescence evidence is obtained

#### Scenario: Generic success without an outcome
- **WHEN** a harness reports successful execution but emits no valid declared-outcome result
- **THEN** the visit remains unresolved with a protocol diagnostic rather than taking a success route

#### Scenario: Foreign or undeclared result
- **WHEN** the final result names another visit or an outcome absent from the current node
- **THEN** it is rejected without changing tokens, joins, or counters

### Requirement: Independent execution authority
Live calls SHALL use an explicit operator-supplied authority profile, separate from prompts and selected skills. Skill metadata, repository instructions, missing approvals, and model requests SHALL NOT expand that authority. Credential values SHALL NOT be stored in frozen factories, normal diagnostics, or process arguments. Implicit all-permission or ambient executable-customization loading SHALL NOT be enabled.

#### Scenario: Skill requests broader permissions
- **WHEN** a captured skill declares allowed tools or requests approval bypass
- **THEN** preparation does not change the operator's tool or permission profile or execute a skill script

#### Scenario: Approval cannot be obtained
- **WHEN** a harness requests authority outside the configured profile and no approval channel is provided
- **THEN** the request is denied or reported unsupported without implicit approval or a fabricated workflow outcome

### Requirement: Bounded responsive transport
Adapter protocol records, pending requests, output retention, operation count, and connection recovery SHALL have finite configured bounds. Output SHALL be consumed without blocking cancellation or completion processing. Malformed, oversized, truncated, or disconnected streams SHALL produce explicit uncertainty or failure rather than partial success. Diagnostic truncation SHALL NOT discard completion evidence silently.

#### Scenario: Output flood during a pause
- **WHEN** a child floods stdout and stderr while pause is requested
- **THEN** retained output stays bounded and stop handling remains responsive without interpreting truncated data as completion

#### Scenario: Oversized protocol record
- **WHEN** a protocol record exceeds its configured size bound
- **THEN** the adapter reports a protocol problem and attempts controlled stopping without advancing a route

### Requirement: Evidence based native reconciliation
Inspection SHALL distinguish authoritative never-started, active, quiescent, completed, and unknown evidence under the original operation identity. Native session history, an absent process, PID equality, transport errors, or absent journal data alone SHALL NOT prove completion or never-started. Reattachment SHALL NOT resend ambiguously accepted work. Unknown evidence SHALL block normal advancement.

#### Scenario: Prompt acceptance response is lost
- **WHEN** transport fails after a prompt may have been accepted
- **THEN** inspection reconciles the original operation or reports unknown without sending the original prompt again

#### Scenario: A PID has been reused
- **WHEN** the stored PID refers to a different process instance
- **THEN** the adapter does not attach to or terminate that process and reports insufficient evidence

#### Scenario: Proven pre-admission connection failure
- **WHEN** a bounded connection retry occurs before the adapter can have admitted operation work
- **THEN** it retains the same operation identity and does not exceed its configured retry allowance

### Requirement: Operation wide stopping
Stopping SHALL close new operation-owned admission and request cancellation or settlement of existing work. Suspension SHALL be reported only after the supported profile proves its managed scope quiescent. Client-future cancellation, turn-ending output, and parent exit alone SHALL NOT provide that proof. Nonresumable interrupted work SHALL remain distinguishable from resumable work and SHALL NOT be replayed on resume.

#### Scenario: Work survives a turn response
- **WHEN** a turn ends but a descendant, queued follow-up, or remote operation may remain active
- **THEN** the adapter reports active or unknown until its supported lifecycle contract proves quiescence

#### Scenario: Interrupted work cannot resume
- **WHEN** a command has been terminated and the backend cannot continue that same execution
- **THEN** a subsequent resume reports reconciliation required rather than starting the command again

#### Scenario: Scope proof is unavailable on the host
- **WHEN** the launch profile cannot establish the required process or backend lifecycle scope on the current host
- **THEN** live launch is refused rather than treating a weaker process check as equivalent proof

### Requirement: Literal real command execution
A command SHALL execute its declared argument vector in the explicit bound working directory and environment without an inserted shell, argument interpolation, or automatic retry. Only an explicitly declared shell executable SHALL introduce shell interpretation. Executable launch failure SHALL remain distinct from termination after a successful launch.

#### Scenario: Shell metacharacters are ordinary arguments
- **WHEN** a non-shell command receives arguments containing spaces, wildcard characters, or shell metacharacters
- **THEN** the child receives those argument values without shell expansion or execution of additional commands

#### Scenario: Command cannot launch
- **WHEN** process creation definitively fails before the command starts
- **THEN** the original operation produces launch-error evidence once without an automatic retry

### Requirement: Mechanical command termination
Normal zero and nonzero exits SHALL select their existing mechanical outcomes. An attributable unsolicited post-launch signal termination SHALL select `exited_nonzero` while preserving its actual termination cause. It SHALL NOT be labeled launch failure or assigned a fabricated numeric exit code. ADM-induced interruption SHALL be recorded as interruption, not silently converted into a workflow completion or command retry.

#### Scenario: Real command exits
- **WHEN** a launched command exits with zero or a nonzero numeric code
- **THEN** the corresponding configured exit route is eligible once after its receipt commits

#### Scenario: Command dies from an external signal
- **WHEN** an attributable launched command is terminated by an external signal outside ADM cancellation
- **THEN** its recorded signal cause maps to `exited_nonzero`, not `launch_error`

#### Scenario: Administrative cancellation of a command
- **WHEN** ADM stops a running command before attributable normal completion
- **THEN** its interruption evidence does not invent an exit outcome or authorize a replacement invocation

### Requirement: Durable human question gateway
A library gateway SHALL expose the runner's pending question, run, visit, choices and committed revision and accept explicit identified choices through the existing durable control path. It SHALL report success only after the answer commits. EOF, disconnect, stale or duplicate input, and absent input SHALL NOT imply approval, answer another visit, or advance twice.

#### Scenario: Answer a restored question
- **WHEN** a run restarts with a pending question and the operator submits a declared choice for its original identity
- **THEN** the gateway reports success only after the existing question's answer and transition commit

#### Scenario: Frontend disappears
- **WHEN** a gateway consumer disconnects or supplies no input
- **THEN** the question remains pending and an independent sibling can still finish

#### Scenario: Duplicate or stale answer
- **WHEN** a submitted answer repeats an already answered question or names an obsolete visit
- **THEN** it reports the prior answer or a rejection without answering a new question or repeating its transition

### Requirement: Verified support profiles
A harness SHALL be advertised as dispatchable only for implemented version and capability profiles with executable lifecycle conformance coverage. Research entries and pending adapter names SHALL NOT imply operational support. Default tests SHALL require no model credentials or paid service, and live smoke checks SHALL require explicit opt-in and disclose their tested profile.

#### Scenario: A new harness is only researched
- **WHEN** the support inventory contains an ACP-capable target with no implemented conformant adapter
- **THEN** its status is pending and selecting it for live work fails explicitly

#### Scenario: Credential free acceptance
- **WHEN** the adapter conformance suite runs without any harness installation or model credentials
- **THEN** deterministic protocol fixtures and harmless local child processes exercise success, failure, cancellation and restart without contacting a model service
