# Spec Delta

## ADDED Requirements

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
