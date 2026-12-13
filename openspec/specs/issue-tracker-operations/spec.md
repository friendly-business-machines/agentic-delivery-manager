# issue-tracker-operations Specification

## Purpose

Let prescribed workflows perform explicit issue operations against the user's selected tracker without imposing a delivery lifecycle or configuring tracker tools in agent harnesses.

## Requirements

### Requirement: Six usable tracker integrations
ADM SHALL provide direct workflow integrations for Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues, and Gitea Issues. Each integration SHALL implement list, get, create, title/description updates, and native status changes against a documented supported contract. Unsupported optional features SHALL be distinguished from an unimplemented provider.

#### Scenario: Execute against each requested tracker
- **WHEN** the same basic issue lifecycle fixture is run through each of the six integrations using its supported native statuses and isolated fake transport
- **THEN** every integration lists, reads, creates, edits, and changes status with provider-specific requests rather than returning a provider-wide unsupported placeholder

### Requirement: Explicit operation vocabulary
The operation vocabulary SHALL include capabilities, metadata, list, get, create, update, transition, comments_list, comment_add, relations_list, relation_add, and relation_remove. List SHALL support text search and declared filters. Update SHALL support declared label/assignee changes. Availability of optional operations, filters, fields, and relationship kinds SHALL be explicit per integration.

#### Scenario: Unsupported optional operation
- **WHEN** a workflow requests an unsupported relationship kind or update field
- **THEN** the step returns unsupported without writing an approximation into a comment, label, or description

### Requirement: Native identities and scoped references
Issue references SHALL retain their connection, provider scope, and native identity. ADM SHALL distinguish API IDs from display identifiers and repository-local issue numbers. It SHALL reject mismatched references and SHALL NOT interpret a runner task or proposal identity as a native issue identifier without an explicit binding.

#### Scenario: Same issue number in different repositories
- **WHEN** two configured repositories both contain issue 12
- **THEN** their qualified references remain distinct and an operation targets only its declared connection and scope

#### Scenario: Unbound task identity
- **WHEN** a step requests the current task's issue but only an opaque runner task identity is supplied
- **THEN** it waits for an explicit issue binding without guessing an issue number or querying for an owner

### Requirement: Native status and field semantics
ADM SHALL preserve native statuses, workflow-state IDs, labels, assignees, and provider-specific data without forcing a universal issue lifecycle. Omitted update fields SHALL remain unchanged; clearing and replacement SHALL be explicit. Unsupported fields SHALL NOT be silently discarded. Native defaults applied on create SHALL be disclosed rather than attributed to ADM policy.

#### Scenario: Custom Linear state
- **WHEN** a workflow requests a configured team's native state ID
- **THEN** ADM submits that state without translating it into a fixed ADM ready/in-progress/done vocabulary

#### Scenario: Update preserves unspecified values
- **WHEN** a title-only update is requested
- **THEN** the integration does not send replacement values for the description, labels, assignees, or state

### Requirement: Bounded queries and honest pagination
Collection operations SHALL return bounded pages, explicit continuation information, and native filter semantics. ADM SHALL NOT silently drop unsupported filters or present a truncated or failed query as exhaustive. Empty results SHALL describe only the requested successful page, not task readiness or proposal completion.

#### Scenario: More matches remain
- **WHEN** a successful query reaches its requested page limit with further results available
- **THEN** the result retains a continuation and does not claim that all matches were returned

#### Scenario: Empty page is not delivery completion
- **WHEN** a query returns an empty page
- **THEN** the step reports empty without closing a proposal, selecting another tracker, or synthesizing a complete outcome

### Requirement: Explicit comment operations
Supported comment operations SHALL list native comments and append the requested body without replacing issue descriptions or implementation notes. They SHALL preserve attributable native comment references and available author/time metadata. Requested content that a provider cannot faithfully represent SHALL fail before mutation.

#### Scenario: Post a review finding
- **WHEN** a workflow explicitly adds a supported Markdown comment
- **THEN** the requested body is appended once for that attempt and the issue's description is not rewritten

#### Scenario: Reserved local comment delimiter
- **WHEN** a Backlog.md comment contains an unsupported reserved delimiter
- **THEN** ADM reports an invalid-input failure before calling the mutating tool rather than altering the body silently

### Requirement: Explicit relationship semantics
Relationship operations SHALL distinguish blocking direction, related links, and parent-child structure. Nesting SHALL NOT imply dependency ordering. Supported mutations SHALL use native relationship operations; unavailable atomic add/remove semantics SHALL be reported as unsupported rather than concealed read-modify-write replacement. Cross-tracker links SHALL NOT be synthesized.

#### Scenario: Blocking direction is preserved
- **WHEN** a workflow declares that issue A is blocked by issue B
- **THEN** the provider request makes B the prerequisite and does not reverse the edge

#### Scenario: Native operation only replaces dependencies
- **WHEN** the installed local tracker contract only replaces an entire dependency collection
- **THEN** an incremental relation_add or relation_remove request is unsupported rather than risking overwriting unrelated dependencies

### Requirement: Capability evidence and metadata
Capabilities SHALL distinguish implemented support, verified unavailability, and unknown environment-dependent availability. Metadata SHALL expose supported native configuration data needed for operations, or explicit unavailable fields. A server version, permission, or edition limitation SHALL NOT be converted into false support or false absence of an issue.

#### Scenario: Self-hosted endpoint lacks an optional API
- **WHEN** a supported self-hosted server lacks a relationship endpoint
- **THEN** the step reports that feature as unsupported with its scope while basic issue operations remain usable

#### Scenario: Permission denial is not absence
- **WHEN** a provider authoritatively denies access
- **THEN** ADM preserves a permission error rather than returning an empty successful collection

### Requirement: Runtime credential isolation
Credentials SHALL be resolved through explicit runtime references and SHALL NOT be stored in workflow definitions, frozen connection settings, operation requests, receipts, artifacts, or diagnostics. ADM SHALL NOT transfer tracker credentials into agent harness configuration. Missing credentials SHALL fail before sending a provider request.

#### Scenario: Credential is unavailable
- **WHEN** a credential reference cannot be resolved at execution
- **THEN** no network mutation occurs and the failure identifies the reference without printing secret values

#### Scenario: Provider echoes a credential
- **WHEN** a provider error echoes a configured credential
- **THEN** persisted and displayed diagnostics redact that value and do not retain the raw response

### Requirement: Bounded and destination-scoped transports
Tracker calls SHALL have finite time, request/response size, pagination, and concurrency bounds. HTTP credentials SHALL remain scoped to the configured origin and verified TLS connection. CLI integrations SHALL use argument arrays, bounded noninteractive execution, explicit working directories, and validated identities rather than shell interpolation.

#### Scenario: Redirect to another host
- **WHEN** an authenticated API response redirects to another origin
- **THEN** ADM refuses the redirect rather than forwarding authentication

#### Scenario: Hostile issue text
- **WHEN** a title or comment contains shell metacharacters or resembles a command option
- **THEN** it is passed as validated data and cannot add arguments, run a shell, or choose another executable

#### Scenario: Transport limit is exceeded
- **WHEN** a response or subprocess exceeds a configured bound
- **THEN** ADM stops local processing, preserves whether a mutation may have started, and does not report a fabricated success

### Requirement: No hidden tracker administration
ADM SHALL NOT install tools, initialize tracker stores, start tracker servers, perform login, enable synchronization, or commit/push repository changes implicitly. Unsupported tool versions and missing infrastructure SHALL produce actionable failures. Provider-side automation outside ADM's control SHALL be documented rather than promised absent.

#### Scenario: Local tool or server is missing
- **WHEN** a configured Beads connection lacks its supported tool or prestarted backing service
- **THEN** execution fails without installing, initializing, or starting it

### Requirement: No automatic lifecycle or ownership policy
Only an explicit issue-operation step SHALL authorize its tracker mutation. Terminal success, agent completion, query emptiness, and local writer locks SHALL NOT cause implicit issue closure, claims, heartbeats, progress comments, dependency scheduling, or cross-tracker synchronization. These integrations SHALL NOT promise distributed fencing or exactly-once remote effects.

#### Scenario: Successful workflow has no completion operation
- **WHEN** the workflow reaches its succeeded terminal without a tracker mutation step
- **THEN** ADM leaves issue status, ownership, comments, and relationships unchanged

### Requirement: User-managed agent tracker access
An ADM tracker connection SHALL NOT install or inject agent tools, MCP servers, permissions, authentication, or tracker-specific harness configuration. Agent-side operations SHALL remain the user's harness responsibility and SHALL NOT be assumed to have ADM issue-operation receipts.

#### Scenario: Configured connection without harness tools
- **WHEN** an agent's workflow project has an ADM Linear connection but its harness lacks Linear tools
- **THEN** ADM does not synthesize those tools or claim that the agent can access Linear

### Requirement: Provider contract verification
Each integration SHALL document supported tool/API contracts and operation-specific limitations with executable fixtures. Default verification SHALL require no real credentials or production mutations. Live smoke tests SHALL require explicit opt-in and isolated user-selected targets; skipped smoke tests SHALL NOT be reported as successful live verification.

#### Scenario: Default integration suite
- **WHEN** the integration suite runs without credentials or installed tracker tools
- **THEN** fake process/HTTP contracts cover all six providers without contacting production services
