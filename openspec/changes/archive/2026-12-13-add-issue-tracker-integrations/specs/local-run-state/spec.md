# Local Run State Delta

## ADDED Requirements

### Requirement: Versioned issue-capable run state
Issue-capable runs SHALL use an explicitly versioned format. Existing version-1 runs SHALL remain inspectable and executable with their original frozen definitions and semantics, without rewriting them into issue-capable runs. Unknown versions SHALL fail closed. Opening or inspecting a store SHALL NOT itself create tracker operations or resolve credentials.

#### Scenario: Reopen a legacy run
- **WHEN** a valid version-1 run created by the previous implementation is reopened with the new library
- **THEN** it retains its fingerprint, visits, counters, and legacy execution behavior without adding tracker settings or an implicit migration

### Requirement: Durable resolved issue intent
Before a tracker call can begin, the run store SHALL record its stable operation/visit identities, qualified target, frozen connection identity, resolved nonsecret arguments, and request fingerprint. A durable may-have-started boundary SHALL precede releasing a call to the provider. Preparation without that boundary SHALL remain distinguishable from a possibly sent request.

#### Scenario: Crash before the send boundary
- **WHEN** a prepared issue request survives but the durable may-have-started boundary was never committed
- **THEN** recovery can dispatch that same prepared request under its original identity without rereading its source file

#### Scenario: Crash immediately after the send boundary
- **WHEN** the may-have-started boundary committed but no attributable result is durable
- **THEN** recovery treats the call as uncertain even if the crash may actually have occurred before the network send

### Requirement: Durable issue results and artifact recovery
An attributable issue result SHALL be persisted before its repository artifact is published. Result identity and content SHALL remain immutable. Artifact publication and final graph advancement SHALL be restartable from that result without calling the provider again. Result, outcome, receipt, and route facts SHALL be mutually consistent across transactions.

#### Scenario: Restart after result persistence
- **WHEN** a create result is durable but its artifact or final route commit was interrupted
- **THEN** recovery publishes the same recorded result and advances at most once without repeating create

#### Scenario: Conflicting result for one operation
- **WHEN** an operation with an immutable recorded result receives different result content
- **THEN** the new result is rejected without replacing evidence or advancing another route

### Requirement: Evidence-based issue reconciliation
Recovery SHALL distinguish never-released calls, attributable recorded results, and unresolved possibly sent calls. Matching remote state, request timeouts, lost local handles, or absent in-memory adapter entries SHALL NOT prove nonexecution or exactly-once completion. Explicit reconciliation evidence SHALL retain operation attribution and provenance and SHALL NOT rewrite the frozen request.

#### Scenario: Matching issue title is not proof of create completion
- **WHEN** an uncertain create is followed by a search returning an issue with the requested title
- **THEN** ADM does not attribute that issue to the operation or replay the create without stronger evidence

#### Scenario: Explicit completion evidence
- **WHEN** an embedding supplies attributable completion evidence for an unresolved operation through the guarded reconciliation interface
- **THEN** the result and evidence provenance are committed under that original operation and only its declared outcome can advance

### Requirement: Inspectable issue-operation history
Read-only run inspection SHALL expose prepared request identity, qualified target, operation kind, send uncertainty, confirmed result references, artifact publication state, and reconciliation reasons. It SHALL redact configured credential values and avoid retaining raw transport dumps. Inspection SHALL NOT query trackers or change issue state.

#### Scenario: Inspect an uncertain operation offline
- **WHEN** a possibly sent comment operation is inspected without tracker credentials or infrastructure
- **THEN** its preserved target, uncertainty, and known evidence are shown without querying the provider or sending the comment again
