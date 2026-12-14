# factory-configuration Specification

## Purpose

Let users load repository-defined factories and evaluate Python workflow declarations into validated Rust data without executing delivery work.

## Requirements

### Requirement: Versioned mixed-format factory
The system SHALL load `.adm/project.toml` with supported schema versions 1, 2 or 3 and a nonempty project name, without individual source-file lists. Agents SHALL be YAML and workflows SHALL be Python; at least one workflow SHALL exist. The version SHALL govern definition formats and normalized data. Tracker connections and issue operations SHALL require version 2 or later. Version 3 SHALL require explicitly declared workflow starting triggers.

#### Scenario: Load without a file registry
- **WHEN** a supported manifest contains project settings and valid definitions exist in the conventional directories
- **THEN** validation produces one factory without requiring source-file registration

#### Scenario: Unsupported version
- **WHEN** the manifest version is missing, incorrectly typed, or unsupported
- **THEN** validation fails before evaluating workflow Python

### Requirement: Convention-based source discovery
The system SHALL discover YAML agents recursively under `.adm/agents/` and Python workflow entrypoints recursively under `.adm/workflows/`, excluding its `lib/` subtree and `__init__.py` files from entrypoints. Directory-level overrides SHALL be optional. Discovery SHALL use deterministic project-relative ordering and reject duplicate definition IDs rather than apply precedence.

#### Scenario: Add a workflow file
- **WHEN** a new Python entrypoint is added under the workflow root
- **THEN** the next factory load discovers it without a TOML change

#### Scenario: Reusable agent reference
- **WHEN** two workflow files reference the same discovered agent
- **THEN** both resolve to that agent without copying its definition

#### Scenario: Duplicate definitions
- **WHEN** two discovered agent files declare the same ID or two workflows produce the same ID
- **THEN** validation fails and identifies the conflicting sources

### Requirement: Separate helper-module discovery
The system SHALL discover Python helper source under the workflow root's `lib/` subtree and make it importable under `lib`. Helpers SHALL NOT be evaluated as standalone workflow entrypoints. The supplied `adm` API SHALL NOT be shadowed by project modules. Discovery SHALL NOT make arbitrary repository or host Python modules importable.

#### Scenario: Import a local helper
- **WHEN** a workflow imports `lib.helpers` from `workflows/lib/helpers.py`
- **THEN** the helper is available without manifest registration and is not required to produce a workflow

#### Scenario: Filesystem enumeration order changes
- **WHEN** the same discovered sources are enumerated in a different filesystem order
- **THEN** their evaluation ordering and module identities remain deterministic

### Requirement: Repository-contained source paths
The system SHALL resolve optional source-directory settings relative to the manifest directory and instruction references relative to their declaring agent file. It SHALL reject absolute references, missing required sources, and canonical targets outside the project. Discovery and containment checks SHALL cover the manifest, source directories, definition files, helpers, and prompts, including symlink escapes and directory cycles.

#### Scenario: External instruction symlink
- **WHEN** an instruction reference resolves through a symlink outside the project
- **THEN** validation fails without reading the external target's contents

#### Scenario: Manifest outside the project
- **WHEN** `.adm/project.toml` itself is a symlink to an external file
- **THEN** validation rejects it before reading its contents

### Requirement: Strict declarative documents
The system SHALL reject malformed TOML/YAML, duplicate document keys, unknown definition fields, incorrect field types, and empty identifiers. Unknown node kinds and malformed graph data returned from Python SHALL fail validation. Repeated node and route declarations SHALL remain detectable rather than silently overwrite earlier declarations.

#### Scenario: Repeated node declaration
- **WHEN** Python produces two nodes with the same ID
- **THEN** graph validation fails instead of retaining only one node

#### Scenario: Misspelled agent setting
- **WHEN** an agent file contains an unknown instruction-field name
- **THEN** validation reports an unknown-field error in that file

### Requirement: Agent instructions and harness identity
An agent SHALL declare an ID, a nonempty harness identifier, and exactly one of nonempty inline instructions or an instruction-file reference. Instruction files SHALL be loaded as UTF-8 text. Validation SHALL resolve references without requiring an installed adapter, harness, or model credentials; harness identifiers SHALL NOT be restricted to Pi.

#### Scenario: Markdown instructions without Pi installed
- **WHEN** a valid `pi` agent references repository Markdown instructions and Pi is absent
- **THEN** structural validation succeeds and includes the resolved instruction text

#### Scenario: Conflicting instruction sources
- **WHEN** an agent specifies both inline instructions and an instruction-file reference
- **THEN** validation rejects the ambiguous definition

### Requirement: Convention-discovered skill bundles
The system SHALL discover Agent Skills bundles under `.adm/skills/` by `SKILL.md`, without manifest registration. Each bundle SHALL declare a valid skill name and nonempty description in its frontmatter. Malformed metadata and duplicate skill names SHALL fail validation. Supporting bundle files SHALL be resources, not workflow entrypoints.

#### Scenario: Add a skill bundle
- **WHEN** a valid `skills/code-review/SKILL.md` bundle is added
- **THEN** the next load discovers it without a TOML change or making it available to any agent automatically

#### Scenario: Conflicting skill identities
- **WHEN** two bundles declare the same skill name
- **THEN** validation identifies both sources rather than relying on discovery precedence

### Requirement: Explicit per-agent skill availability
An agent's optional `skills` list SHALL identify exactly its available factory skills and SHALL default to empty. Unknown or duplicate references SHALL fail validation. Discovery SHALL NOT add unlisted skills to an agent. Availability SHALL NOT imply invocation, automatic script execution, or additional tool permissions.

#### Scenario: Reviewer-only skill
- **WHEN** a reviewer lists `code-review` and a developer omits its skill list
- **THEN** the resolved reviewer has that skill available and the developer has no factory skills

#### Scenario: Unknown skill reference
- **WHEN** an agent lists a name absent from the discovered skill catalog
- **THEN** validation fails at that agent's skill reference

### Requirement: Captured skill resources
The resolved factory SHALL capture selected skills' metadata, instruction text, and supporting bundle files with finite host-controlled size bounds. Files and symlink targets SHALL remain inside both the bundle and project. Selected content SHALL be included in the factory fingerprint and SHALL NOT depend on live source files. Skill scripts SHALL NOT execute during loading.

#### Scenario: Skill changes after loading
- **WHEN** a selected skill script or instruction file changes after a factory has been loaded
- **THEN** the returned skill contents and fingerprint remain unchanged until a new load

#### Scenario: Skill resource escapes its bundle
- **WHEN** a selected bundle contains a resource symlink pointing outside the bundle
- **THEN** validation rejects the resource without reading the external target's contents

### Requirement: Monty definition evaluation
The system SHALL evaluate workflow Python using Monty embedded directly in ADM, without CPython or an evaluator subprocess. The public API SHALL construct inert nodes, routes, and policies. Each entry file SHALL produce one workflow declaration. Python functions and discovered helpers SHALL support reuse; evaluation SHALL NOT dispatch nodes or perform runtime task-selection loops.

#### Scenario: Function builds workflow data
- **WHEN** a definition calls a helper that creates repeated node declarations
- **THEN** Monty produces inert workflow data that Rust subsequently validates

#### Scenario: No workflow result
- **WHEN** evaluation succeeds but returns a scalar or no workflow declaration
- **THEN** validation rejects the result rather than accepting an empty workflow

### Requirement: Restricted definition capabilities
Definition evaluation SHALL receive only the declaration API and captured helper source from the discovered helper subtree. It SHALL NOT expose delivery callbacks, arbitrary host files, environment values, network access, Beads access, process execution, or unrestricted imports. Requested capabilities outside this definition boundary SHALL fail closed.

#### Scenario: Attempted delivery during loading
- **WHEN** workflow Python attempts to run a command, access Beads, or import an unavailable host capability
- **THEN** evaluation fails without performing the requested action

#### Scenario: Discovered helper import
- **WHEN** a workflow imports a helper module from the discovered `lib` namespace
- **THEN** the module is evaluated from the captured repository source, not a host Python installation

### Requirement: Resource-limited in-process evaluation
Evaluation SHALL use finite host-controlled interpreter-time and recursion limits plus bounded source and result sizes. Interpreter memory SHALL remain uncapped; no global allocator SHALL be installed to enforce a memory budget. Returned errors SHALL reject partial graphs. These controls SHALL NOT imply OOM/crash containment, an OS sandbox, or a hard compilation deadline.

#### Scenario: Unbounded definition loop
- **WHEN** workflow Python loops indefinitely during normal interpreter execution
- **THEN** the interpreter execution budget ends evaluation with a validation error identifying the source file

#### Scenario: Invalid or oversized declaration result
- **WHEN** evaluation returns malformed or oversized workflow data
- **THEN** validation rejects it without accepting a partial factory

#### Scenario: No evaluation process launch
- **WHEN** ADM validates a Python workflow definition
- **THEN** it calls the embedded interpreter without launching an evaluation worker process

### Requirement: Data-only resolved factory
Successful loading SHALL return a data-only Rust representation containing resolved prompts, explicit agent skill availability and captured resources, source provenance, and the normalized workflow graph. It SHALL retain no Python execution continuation or live source-file dependency. The representation SHALL support deterministic serialization and a content fingerprint for later freezing by the delivery layer.

#### Scenario: Source changes after loading
- **WHEN** a source or instruction file changes after a factory has been loaded
- **THEN** the previously returned representation remains unchanged

#### Scenario: Repeated unchanged load
- **WHEN** identical captured sources are evaluated into identical declarations twice
- **THEN** their canonical resolved representations have the same fingerprint

#### Scenario: Discovery after a snapshot
- **WHEN** a new workflow file is added after a factory representation has been returned
- **THEN** the existing representation remains unchanged and only a subsequent load discovers the new source

### Requirement: Offline validation without delivery side effects
Validation SHALL NOT invoke a harness, execute a declared command, request human input, access Beads, contact a network service, or modify the project. In-process workflow Python evaluation SHALL be permitted but SHALL NOT constitute delivery execution. Validation SHALL NOT launch an evaluation worker or delivery subprocess.

#### Scenario: Command declaration with side effects
- **WHEN** a workflow declares a command that would create a file if executed
- **THEN** validation accepts or rejects its structure without launching it or creating the file

#### Scenario: Skill contains executable resources
- **WHEN** a selected skill bundles a script that would create a file if executed
- **THEN** validation captures the script as data without launching it or creating the file

### Requirement: Validation CLI and diagnostics
The system SHALL expose `adm factory validate [--project <directory>]`, defaulting to the current directory without ancestor discovery. Valid input SHALL return exit code 0; invalid input SHALL return nonzero without a success result. Errors SHALL identify a source file and logical definition location, with source line/column when available.

#### Scenario: Project selected from elsewhere
- **WHEN** the command is run from another directory with an explicit valid project directory
- **THEN** it validates the selected project's factory and returns success

#### Scenario: Invalid Python or graph reference
- **WHEN** a workflow has invalid syntax or a route to a nonexistent node
- **THEN** validation reports the Python source and available syntax location or workflow/node/route location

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
