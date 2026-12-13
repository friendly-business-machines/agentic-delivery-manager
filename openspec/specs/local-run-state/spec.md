# local-run-state Specification

## Purpose

Preserve inspectable execution progress and frozen definitions in local durable state so a surviving environment can safely reconcile and continue interrupted workflow runs.

## Requirements

### Requirement: Frozen run record
Before dispatch, a run SHALL durably record its state-format version, run identity, selected workflow, proposal identity, project and environment identities, complete resolved factory, and matching fingerprint. Reopening SHALL use that record without loading current definitions. Editing or deleting the original factory files SHALL NOT change an existing run.

#### Scenario: Definitions change after creation
- **WHEN** factory sources, prompts, or selected skill resources change after a run is created
- **THEN** reopening uses the captured factory and original fingerprint rather than replacing them with current content

#### Scenario: No source tree is needed for recovery
- **WHEN** a valid run store survives but its original factory definition files are unavailable
- **THEN** its frozen graph and captured instructions remain available without evaluating Python

### Requirement: Transactional execution progress
Each accepted transition SHALL atomically commit its receipt, resulting visit or token state, applicable counters, round facts, runtime checkpoint, and revision. Dispatch intent SHALL commit before the adapter is called. Acknowledgement SHALL follow successful persistence; failed or interrupted writes SHALL NOT expose partially applied transitions.

#### Scenario: Crash before dispatch intent commits
- **WHEN** persistence fails before an operation's dispatch intent is committed
- **THEN** the adapter is not called and the prior durable state remains authoritative

#### Scenario: Crash while a completion commits
- **WHEN** a failure interrupts receipt and transition persistence
- **THEN** reopening sees either the prior state or the complete transition, never an incremented counter without its matching progress

#### Scenario: Committed receipt is delivered again
- **WHEN** a completion acknowledgement was lost after its transaction committed
- **THEN** redelivery is recognized without advancing again or consuming another route allowance

### Requirement: Exclusive local run writer
A run store SHALL allow at most one local execution writer at a time and reject stale writer revisions. It SHALL permit consistent read-only inspection while execution owns the writer. This protection SHALL NOT be represented as a Beads claim, distributed lease, or permission to execute a proposal owned elsewhere.

#### Scenario: Concurrent writer is refused
- **WHEN** a second local controller opens an already owned run for execution
- **THEN** it cannot dispatch work or modify that run's state

#### Scenario: Reader observes a committed revision
- **WHEN** inspection overlaps a writer transaction
- **THEN** the reader observes one complete committed revision rather than mixed old and new progress

#### Scenario: Dead writer is replaced locally
- **WHEN** the operating system releases a dead controller's writer lock
- **THEN** a new controller can acquire the run for reconciliation and stale controller events cannot mutate its new revision

### Requirement: State compatibility and integrity
Opening a run SHALL validate its supported state version, factory fingerprint, graph references, identities, and execution-state consistency before dispatch. Unsupported, corrupt, or incomplete state SHALL fail closed without silently creating an empty run, discarding receipts, or resetting counters. This validation SHALL NOT require Python evaluation.

#### Scenario: Unsupported state version
- **WHEN** the stored state version is not supported
- **THEN** opening fails with a compatibility error and leaves the store unchanged

#### Scenario: Snapshot or progress is inconsistent
- **WHEN** the fingerprint is wrong or stored visits, rounds, or counters reference inconsistent graph state
- **THEN** dispatch is refused without repairing the record by guessing

### Requirement: Same-environment restart
Restart SHALL verify the stored project and environment identities, restore committed progress, and reconcile unfinished operations before normal dispatch. Completed visits SHALL NOT run again. Pending questions, partial joins, task bindings, scoped allowances, and interrupted visit identities SHALL survive restart. Cross-environment restoration SHALL NOT be inferred from possession of a copied store.

#### Scenario: Restart at a pending question
- **WHEN** a run is reopened while waiting for a human choice
- **THEN** the same pending question and visit are restored without synthesizing a choice or repeating prior work

#### Scenario: Restart with a partial join
- **WHEN** one branch is committed complete and a sibling remains unfinished
- **THEN** the completed branch's receipt survives and only unfinished operations require reconciliation

#### Scenario: Environment identity differs
- **WHEN** the current project or environment identity does not match the run record
- **THEN** automatic resume is refused without launching replacement operations

### Requirement: Reconciliation of uncertain operations
An unfinished durable intent SHALL be inspected through its stable operation identity. Proven completion SHALL be recorded; an existing resumable operation SHALL be reattached. Recovery dispatch SHALL require proof the operation never started. Unknown state SHALL block normal advancement for reconciliation, not trigger command retry, a fresh agent session, or a fabricated completion.

#### Scenario: Operation finished before its receipt persisted
- **WHEN** an adapter proves that an operation with durable intent has completed
- **THEN** recovery records that completion under its original visit rather than starting another operation

#### Scenario: Operation is still resumable
- **WHEN** an adapter reports the original operation and session are still resumable
- **THEN** recovery reattaches to that operation without creating a new visit or session

#### Scenario: Intent was never dispatched
- **WHEN** adapter inspection authoritatively proves that the operation identity has never started
- **THEN** its existing committed intent may be dispatched without allocating a replacement command attempt

#### Scenario: Operation state cannot be established
- **WHEN** inspection cannot establish whether an operation started or finished
- **THEN** the run reports reconciliation required and does not blindly repeat or declare success

### Requirement: Persistent runtime accounting
Consumed runtime and runtime-exhaustion state SHALL be durably checkpointed without serializing a process-local clock origin. Restart SHALL continue from committed consumed time without adding ADM downtime, subtracting prior work, or replenishing an exhausted budget. An unclean stop SHALL disclose any unmeasured interval after its last checkpoint rather than claim exact crash-time accounting.

#### Scenario: Downtime does not consume the remaining allowance
- **WHEN** a run has consumed nine seconds of a ten-second budget, stops at a checkpoint, and is reopened much later
- **THEN** one further second of chargeable work exhausts the budget regardless of the stopped interval

#### Scenario: Exhaustion handler survives restart
- **WHEN** a run restarts after entering its runtime-limit handler
- **THEN** its exhaustion latch and handler progress survive without another handler activation or a fresh full budget

#### Scenario: Unclean stop leaves a checkpoint gap
- **WHEN** a crash occurs after the last committed time checkpoint
- **THEN** inspection reports the last committed duration and the unmeasured crash-tail uncertainty without charging stopped wall time as execution

### Requirement: Storage failure stops advancement
If durable progress cannot be confirmed, the runner SHALL stop new dispatch and report a storage problem rather than advance only in memory or claim durable pause or completion. Existing operations SHALL receive best-effort suspension where possible. Recovery SHALL inspect the last committed state before deciding what can continue.

#### Scenario: Completion persistence fails
- **WHEN** a fake operation completes but its receipt cannot be committed
- **THEN** the runner does not dispatch its successor or report durable completion and recovery reconciles the outstanding intent

#### Scenario: Pause persistence fails
- **WHEN** operations are quiescent but the pause checkpoint cannot be committed
- **THEN** the controller reports the persistence failure rather than acknowledging a durable pause

### Requirement: Read-only run inspection
The library SHALL expose a consistent run view containing its revision, definition fingerprint, execution phase, contexts, visits, rounds, pending questions, limit state, consumed runtime, and outstanding reconciliation reasons. Inspection SHALL NOT dispatch work, advance routes, change counters, or reevaluate definitions.

#### Scenario: Inspect a stopped run
- **WHEN** a run with unfinished operations is opened for inspection only
- **THEN** its committed state is reported without reconciling through an adapter or starting delivery actions

### Requirement: Durable adapter operation evidence
Live adapters SHALL retain versioned private evidence under the stable run and operation identity independently of controller futures. Launch admission SHALL be recorded before external effects. Unacknowledged completions SHALL survive controller replacement and remain replayable until durably acknowledged. Journal failure or missing evidence SHALL NOT authorize dispatch, erase uncertainty, or fabricate never-started proof.

#### Scenario: Crash after admission but before acceptance is known
- **WHEN** a durable launch marker exists and the controller disappears before native acceptance can be established
- **THEN** recovery inspects that original operation or reports unknown without submitting another attempt

#### Scenario: Crash before any adapter admission
- **WHEN** a verified intact journal and its exclusive ownership authoritatively establish that the committed runner intent never reached external admission
- **THEN** inspection can report never-started for that original operation without allocating a replacement identity

#### Scenario: Completion exists before runner acknowledgement
- **WHEN** native completion was journaled but the runner receipt was not committed or its acknowledgement was lost
- **THEN** recovery can redeliver that same completion and the runner applies its transition no more than once

#### Scenario: Journal is missing or cannot commit
- **WHEN** an expected adapter journal is absent, corrupt, unsupported or unable to confirm a write
- **THEN** live advancement stops and reports the storage or evidence problem rather than opening an empty replacement journal

### Requirement: Durable native bindings
Live evidence SHALL bind the immutable request and frozen factory to its project, environment, launch profile, working directory, session and attributable native operation identities. Reopen SHALL verify those bindings before attachment or continuation. A copied session, changed payload, reused PID, or changed launch authority SHALL NOT silently replace the original binding. Credential values SHALL NOT form part of the stored profile.

#### Scenario: Native identity changes
- **WHEN** a saved session or process locator resolves to another operation, environment or process instance
- **THEN** the adapter refuses automatic attachment and preserves the outstanding reconciliation reason

#### Scenario: Authority changes on restart
- **WHEN** a replacement controller supplies a changed tool, model, working-directory or execution-authority profile
- **THEN** it does not apply that profile to an unfinished operation without a separately authorized compatibility decision

### Requirement: Adapter related format compatibility
New termination and adapter-evidence records SHALL have explicit supported versions. Existing supported legacy run records SHALL remain inspectable without reinterpretation; any required write migration SHALL be explicit, exclusive and atomic before dispatch. Unsupported or interrupted migrations SHALL leave a complete supported version or a clear refusal, preserving receipts, limits and frozen definitions.

#### Scenario: Inspect a legacy numeric command receipt
- **WHEN** a legacy run contains a numeric exit or the legacy launch-error representation
- **THEN** inspection preserves its original meaning and does not infer a signal, reset progress, or launch work

#### Scenario: Upgrade fails during a transaction
- **WHEN** an explicitly requested format upgrade fails before or during commit
- **THEN** reopening sees either the complete prior version or the complete upgraded version with unchanged logical progress

#### Scenario: Older software opens a newer format
- **WHEN** software without the new termination or evidence format support opens an upgraded run
- **THEN** it fails closed with a compatibility error rather than partially executing or repairing the run

### Requirement: Versioned issue-capable run state
Issue-capable runs SHALL use explicitly versioned frozen definitions independently of the store format. Legacy version-1 stores SHALL remain inspectable with original frozen bytes and progress; execution SHALL require explicit, exclusive, atomic migration before resume, without changing the frozen factory or adding issue capability. Opening or inspecting SHALL NOT migrate, dispatch work, create tracker operations, or resolve credentials. Unknown versions SHALL fail closed.

#### Scenario: Reopen a legacy run
- **WHEN** a valid version-1 run created by the previous implementation is reopened with the new library
- **THEN** inspection preserves its fingerprint, visits and counters, execution requires explicit migration, and subsequent resume retains its frozen factory and completed work without adding tracker settings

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
