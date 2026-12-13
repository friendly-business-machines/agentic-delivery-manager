# Delivery Execution Delta

## ADDED Requirements

### Requirement: Direct issue-operation dispatch
The runner SHALL dispatch issue nodes through explicitly supplied tracker integrations under their stable run, visit, and operation identities. It SHALL NOT turn issue nodes into command or agent requests. Dispatch SHALL consume the same finite execution capacity as other nonhuman work and SHALL NOT invoke Python or modify the graph.

#### Scenario: First-class issue step runs without command adapters
- **WHEN** a frozen issue-only graph is executed with an issue integration and no live command or harness adapters
- **THEN** the declared issue steps execute directly and no nested ADM command or agent session is launched

#### Scenario: Parallel issue calls respect capacity
- **WHEN** a fork exposes more issue steps than available execution slots
- **THEN** the runner bounds active calls while retaining all ready branches

### Requirement: Explicit branch-local issue bindings
An issue node using a context target SHALL require a qualified issue binding for its declared task or proposal and connection. The runner SHALL capture that binding for the visit and isolate it between parallel tokens. Missing bindings SHALL wait without selecting work or guessing from text; supplying a binding SHALL NOT imply an ownership claim.

#### Scenario: Parallel task targets are isolated
- **WHEN** two task-context branches receive bindings for different native issues
- **THEN** each issue call retains its own target and neither branch changes the other's issue binding

#### Scenario: No task-selection policy is installed
- **WHEN** an issue query returns candidate tasks
- **THEN** its result does not populate the task-context port, acquire a claim, or choose a task unless an independently prescribed workflow action supplies a binding

### Requirement: Resolve issue requests before dispatch
The runner SHALL resolve and validate declared runtime input files and target bindings into one bounded immutable request before recording dispatchable intent. File reads SHALL be workspace-contained and reject duplicate keys or malformed data. A request-file edit after intent SHALL NOT alter the request used by an interrupted visit or its recovery.

#### Scenario: Request file changes during execution
- **WHEN** a comment request is durably prepared and its source file is subsequently edited
- **THEN** the visit retains the prepared comment body and fingerprint rather than rereading a different request

#### Scenario: Runtime request file escapes containment
- **WHEN** a declared request path resolves outside the workspace or through an unsafe path component
- **THEN** execution records a definitive input failure without calling the provider

### Requirement: Confirmed issue results precede advancement
The runner SHALL accept only attributable issue results matching the operation and visit. Confirmed results SHALL retain their structured data and diagnostic category. Declared repository result artifacts SHALL publish from that durable result before successor dispatch. Artifact publication failure SHALL block advancement without repeating the provider operation.

#### Scenario: Duplicate issue result
- **WHEN** an already recorded issue result is delivered again
- **THEN** it does not repeat the remote operation, advance another route, or consume another traversal

#### Scenario: Artifact publication fails after a successful create
- **WHEN** the create result is durable but its declared artifact cannot be published
- **THEN** the created issue reference remains inspectable and the successor waits without creating another issue or routing the create as failed

### Requirement: Honest issue interruption and cancellation
Stopping a local request SHALL NOT be treated as proof that a remote mutation did not apply or that remote processing ended. Uncertain or partially applied issue operations SHALL block normal advancement and require evidence-based reconciliation. A routable failed result SHALL require definitive failure evidence; restart SHALL NOT retry an uncertain call automatically.

#### Scenario: Timeout after a comment may have been accepted
- **WHEN** the provider may have accepted a comment before its response was lost
- **THEN** the visit enters reconciliation-required state without taking failed or sending the comment again

#### Scenario: Cancellation cannot establish remote quiescence
- **WHEN** pause cancels local HTTP work but remote execution state remains unknown
- **THEN** the runner reports unresolved reconciliation rather than acknowledging a durably quiescent pause

## MODIFIED Requirements

### Requirement: Bounded adapter-driven execution
The runner SHALL use injected execution, context, and time boundaries with a positive bound on in-flight operations. Fake execution adapters and simulated human inputs SHALL remain side-effect-free. Live issue operations SHALL require explicitly supplied tracker integrations; live harness and command adapters remain separate capabilities. Validation SHALL remain separate and side-effect-free.

#### Scenario: Execution capacity is bounded
- **WHEN** a fork has more ready operations than the configured capacity
- **THEN** dispatch respects that capacity without dropping ready branches or blocking completion processing

#### Scenario: Fakes cannot launch delivery side effects
- **WHEN** a fake-driven workflow declares commands and agents with selected skill scripts
- **THEN** only fake operations are recorded and no command, script, harness, Beads, Git mutation, or network action is invoked

#### Scenario: Fake issue execution has no live fallback
- **WHEN** an issue-only workflow is run with a fake integration
- **THEN** it records simulated issue operations without opening a local tracker or falling back to a network integration
