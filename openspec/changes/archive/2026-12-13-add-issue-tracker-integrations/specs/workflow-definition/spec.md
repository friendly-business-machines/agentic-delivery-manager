# Workflow Definition Delta

## ADDED Requirements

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

## MODIFIED Requirements

### Requirement: Explicit completion and durable handoff conventions
A terminal SHALL declare a nonempty label and a result of `succeeded`, `failed`, or `blocked`, without outgoing routes or executable fields. A successful terminal SHALL NOT imply a PR, merge, or issue-tracker status update. Repository files and selected issue-tracker records SHALL be the cross-node handoff convention; the schema SHALL NOT introduce node output payloads or input-binding expressions.

#### Scenario: Factory-defined delivery endpoint
- **WHEN** a factory ends after its own chosen artifact, approval, or integration steps
- **THEN** structural validation does not impose a built-in merge or issue-closing step

#### Scenario: No hidden recovery workflow
- **WHEN** a valid definition contains no recovery entrypoint
- **THEN** validation does not require or generate one
