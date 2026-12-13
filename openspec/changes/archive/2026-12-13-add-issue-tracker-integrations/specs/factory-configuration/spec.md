# Factory Configuration Delta

## ADDED Requirements

### Requirement: Named declarative tracker connections
A version-2 manifest SHALL support named issue-tracker connections with strict provider-specific nonsecret settings and credential references. Issue nodes SHALL resolve their declared tracker name during validation. Unknown providers, unknown settings, ambiguous scopes, and inline credential values SHALL be rejected without probing the environment.

#### Scenario: Two explicit tracker connections
- **WHEN** a factory declares GitHub and Linear connections and different issue nodes name each one
- **THEN** validation resolves each node to its declared connection without introducing cross-tracker synchronization

#### Scenario: Unknown connection
- **WHEN** an issue node names an undeclared tracker
- **THEN** validation identifies that node and missing connection without querying any tracker

### Requirement: Frozen nonsecret tracker settings
Resolved factories SHALL capture issue declarations, connection settings, and runtime credential references into deterministic fingerprinted data. Changing those sources SHALL NOT change an existing run. Secret values and live client handles SHALL NOT be captured. Runtime request/result files SHALL remain execution artifacts, not sources evaluated during factory loading.

#### Scenario: Endpoint changes after freezing
- **WHEN** a connection's endpoint or repository changes after a run is created
- **THEN** its issue steps retain the frozen endpoint and repository instead of rereading the live manifest

#### Scenario: Runtime credential rotation
- **WHEN** a credential value changes while its configured reference stays the same
- **THEN** a later authorized execution can resolve the replacement value without embedding it into the frozen definition

### Requirement: Issue declarations validate offline
Factory validation SHALL check issue node structure, connection references, operation schemas, routes, and input/artifact path declarations without invoking a tracker, opening its database, resolving credentials, contacting a network, or reading runtime request files. Provider availability that requires live evidence SHALL remain a runtime concern.

#### Scenario: Tracker infrastructure is unavailable
- **WHEN** a structurally valid version-2 factory is validated without bd, backlog, network access, or tracker credentials
- **THEN** validation succeeds without installing tools, creating state, or contacting a service

#### Scenario: Unsupported optional feature is a workflow concern
- **WHEN** a valid operation is unavailable on the chosen provider but the issue node declares its unsupported route
- **THEN** structural validation preserves the node so execution can take that route, while still rejecting unknown operation names or malformed arguments

### Requirement: Versioned factory compatibility
Version-1 factories and frozen records SHALL remain readable with their original canonical representation and semantics. Issue operations and connection settings SHALL require version 2. New issue-capable snapshots SHALL be explicitly versioned; unsupported formats SHALL fail closed without rewriting existing definitions or snapshots.

#### Scenario: Existing factory without tracker settings
- **WHEN** the original version-1 example factory is loaded and its saved version-1 snapshot is inspected
- **THEN** the factory still validates and the saved snapshot's fingerprint remains valid without an automatic format migration

## MODIFIED Requirements

### Requirement: Versioned mixed-format factory
The system SHALL load `.adm/project.toml` with supported `schema_version = 1` or `schema_version = 2` and a nonempty project name, without requiring individual source-file lists. Agents SHALL be YAML and workflows SHALL be Python. At least one workflow SHALL exist. The manifest version SHALL govern the discovered definition formats and normalized graph contract; issue operations and tracker connections SHALL require version 2.

#### Scenario: Load without a file registry
- **WHEN** a supported manifest contains project settings and valid definitions exist in the conventional directories
- **THEN** validation produces one factory without requiring source-file registration

#### Scenario: Unsupported version
- **WHEN** the manifest version is missing, incorrectly typed, or unsupported
- **THEN** validation fails before evaluating workflow Python
