# Spec Delta

## MODIFIED Requirements

### Requirement: Versioned mixed-format factory
The system SHALL load `.adm/project.toml` with supported schema versions 1, 2 or 3 and a nonempty project name, without individual source-file lists. Agents SHALL be YAML and workflows SHALL be Python; at least one workflow SHALL exist. The version SHALL govern definition formats and normalized data. Tracker connections and issue operations SHALL require version 2 or later. Version 3 SHALL require explicitly declared workflow starting triggers.

#### Scenario: Load without a file registry
- **WHEN** a supported manifest contains project settings and valid definitions exist in the conventional directories
- **THEN** validation produces one factory without requiring source-file registration

#### Scenario: Unsupported version
- **WHEN** the manifest version is missing, incorrectly typed, or unsupported
- **THEN** validation fails before evaluating workflow Python

## ADDED Requirements

### Requirement: Workflow starting-trigger validation
In version 3, each workflow SHALL declare a nonempty set of named starting triggers, including manual invocation, issue-tracker triggers, or both. Names SHALL be unique within their workflow. Unknown types, duplicate names and absent starting triggers SHALL fail validation. The trigger-aware declaration contract SHALL NOT be silently applied to older source formats or snapshots.

#### Scenario: Missing starting point
- **WHEN** a version-3 workflow has no declared starting trigger
- **THEN** validation rejects the workflow instead of adding an implicit manual trigger

#### Scenario: Explicit manual starting point
- **WHEN** a version-3 workflow declares manual invocation without any tracker connections
- **THEN** it validates without requiring issue-tracker settings

#### Scenario: Trigger names are local
- **WHEN** different workflows each declare a starting trigger named `ready`
- **THEN** validation preserves both under their owning workflow identities while rejecting duplicate names within one workflow

### Requirement: Tracker references and Boolean criteria validate offline
Issue-tracker triggers SHALL resolve named connections from `project.toml` and normalize bounded AND/OR expressions into owned data. Validation SHALL reject unknown references, malformed or empty expressions and unsupported declaration fields without tracker access. Explicit match-all SHALL be distinguishable from accidentally omitted criteria.

#### Scenario: Shared connections and multiple sources
- **WHEN** two workflows share one connection and one of those workflows also declares a trigger against another connection
- **THEN** all references resolve without a global factory tracker or cross-tracker synchronization

#### Scenario: Grouped criteria
- **WHEN** a workflow declares one issue trigger with `open AND (ready OR urgent)` criteria
- **THEN** validation preserves the grouping as one trigger declaration rather than creating a trigger per alternative

#### Scenario: Malformed criterion
- **WHEN** a condition is misspelled, a Boolean group is empty, a connection is unknown, or criteria are absent without explicit match-all
- **THEN** validation identifies the workflow, trigger and invalid declaration without querying the tracker

### Requirement: Declarative trigger settings
Version 3 SHALL support project-level backlog defaults and workflow-level backlog overrides, preserving whether a value was omitted. Re-entry activation behavior SHALL be configurable in the workflow definition. Invalid values and unknown settings SHALL fail offline validation. Definition evaluation SHALL NOT invoke triggers or expose tracker, credential or delivery callbacks.

#### Scenario: Inherited backlog behavior
- **WHEN** project settings include backlog and one workflow explicitly overrides that behavior while another omits it
- **THEN** the resolved definition retains the override and inheritance so execution can report each workflow's effective setting

#### Scenario: Invalid setting
- **WHEN** backlog or re-entry configuration has an invalid type or value
- **THEN** validation rejects that setting rather than substituting a permissive default

### Requirement: Frozen trigger data and legacy preservation
Version-3 snapshots SHALL deterministically capture triggers, criteria, connection settings and configured overrides without secrets, live clients or polling state. Supported version-1 and version-2 snapshots SHALL retain their original bytes, fingerprints and execution semantics. Loading or inspecting an older snapshot SHALL NOT add triggers or silently migrate it.

#### Scenario: Source edit after activation
- **WHEN** trigger criteria, workflow steps or backlog settings change after an activation captured its factory
- **THEN** that activation retains its captured definition while a later explicitly loaded factory reflects the changes

#### Scenario: Existing snapshots remain intact
- **WHEN** supported version-1 and version-2 snapshots are loaded and inspected
- **THEN** their canonical bytes and fingerprints remain unchanged and no trigger declarations or polling behavior are inserted

#### Scenario: New source uses old format
- **WHEN** a version-1 or version-2 source attempts to use version-3 trigger declarations or defaults
- **THEN** validation reports the required format revision instead of changing legacy semantics
