# pi-harness-integration Specification

## Purpose

Run factory agent visits through supported Pi RPC profiles without losing frozen instructions, exact skill availability, session isolation, or evidence required for durable workflow advancement.

## Requirements

### Requirement: Version checked native Pi RPC
The Pi adapter SHALL use a supported native RPC profile with correlated commands and independently consumed events. It SHALL reject unsupported versions or required capabilities before prompting. Prompt acceptance, individual message completion, and `agent_end` SHALL NOT be treated as session-level settlement; the supported profile SHALL account for `agent_settled` and operation-owned work.

#### Scenario: Accepted prompt is still running
- **WHEN** Pi acknowledges a prompt and emits `agent_end` while automatic work remains
- **THEN** the visit remains active without emitting an ADM completion

#### Scenario: Unsupported Pi profile
- **WHEN** the installed Pi version lacks the required framing, settlement, resource-isolation or control contract
- **THEN** the adapter refuses the profile before a workflow prompt is sent

#### Scenario: Out of order RPC responses
- **WHEN** Pi answers multiple outstanding commands in a different order from submission
- **THEN** each response is associated with its command identity rather than arrival order

### Requirement: Frozen contextual Pi instructions
Each Pi visit SHALL receive its captured agent instructions, explicit run, operation, visit and proposal/task context, and declared-outcome contract. The adapter SHALL NOT reload mutable prompt sources, infer task IDs, invoke Beads, or accept graph changes from Pi. The final outcome SHALL use the current operation's bounded structured contract rather than free-text keyword matching.

#### Scenario: Prompt file changes after freezing
- **WHEN** the original prompt file is edited or removed before an agent visit
- **THEN** Pi receives the frozen instruction content and original explicit context

#### Scenario: Pi requests another node
- **WHEN** Pi's response requests a new node or route or offers an undeclared outcome
- **THEN** that response cannot alter the graph or select an undeclared destination

### Requirement: Isolated captured Pi skills
Pi SHALL expose exactly the visit's selected captured skills, including an empty set, without ambient user, project or package skills. Preparation SHALL use private contained resources from frozen bytes and SHALL NOT follow resource escapes, execute scripts, infer executable permissions, or grant authority from metadata. Source-tree edits SHALL NOT change a resumed visit's skill inventory.

#### Scenario: Ambient skill must not leak
- **WHEN** global and project skill directories contain unselected skills
- **THEN** Pi's discoverable skill inventory contains only the selected frozen bundles

#### Scenario: No skills selected
- **WHEN** a visit's selected skill set is empty
- **THEN** Pi exposes no discovered skills rather than inheriting the host user's defaults

#### Scenario: Frozen supporting files
- **WHEN** a selected skill's source script changes after capture
- **THEN** the materialized resource retains the captured bytes without running the script during preparation

#### Scenario: Materialized path escapes
- **WHEN** stored resource paths or an existing resource target would escape the private bundle root
- **THEN** preparation fails before exposing or reading the external target through that materialization

### Requirement: Explicit Pi launch authority
Pi SHALL use isolated configuration with explicit model/tool/credential/cwd and required thinking policy. Ambient extensions, MCP, templates and implicit trust SHALL NOT load. Noninteractive readiness failures SHALL block prompting. Approved subscription leases SHALL expose access only, without refresh grants or source-login writes; insufficient validity SHALL block admission. Required low thinking SHALL be verified before prompting. These controls SHALL NOT be called an OS sandbox.

#### Scenario: Host configuration contains executable extensions
- **WHEN** the host user or project has extensions, hooks, MCP servers or package configuration unrelated to the launch profile
- **THEN** the managed Pi session does not load or execute that ambient customization

#### Scenario: Credentials are unavailable
- **WHEN** the explicitly selected provider cannot use its configured credential reference
- **THEN** preparation reports a prerequisite error without interactive login, credential printing, or a fallback model

#### Scenario: Approved subscription credential reuse
- **WHEN** the caller explicitly selects an existing OpenAI subscription credential reference for the bounded OAuth profile
- **THEN** only that provider's short-lived access lease is exposed privately, without copying refresh tokens, changing the source login, inheriting other credentials or using an API-key fallback

#### Scenario: Expiring subscription access lease
- **WHEN** the selected access lease cannot cover the bounded smoke and proactive-refresh safety window
- **THEN** admission fails without login, token refresh, prompt submission or modification of the original credential store

#### Scenario: Required low thinking is not honored
- **WHEN** the low-thinking profile is selected but native state reports another thinking level or an incompatible model/tool policy
- **THEN** preparation fails before prompting rather than silently clamping or using a more expensive fallback

### Requirement: Stable native Pi session binding
Each ADM session SHALL bind durably to its owned Pi session identity and location. Fresh new visits SHALL receive distinct native sessions. Task reuse SHALL obey the existing run, task, agent and lineage isolation. An interrupted visit SHALL retain its original binding; loading history SHALL NOT alone prove that the operation is active, completed, or safe to resend.

#### Scenario: Parallel task sessions
- **WHEN** concurrent sibling visits invoke the same agent for different tasks or lineages
- **THEN** they use separate Pi sessions and cannot mutate one another's conversation

#### Scenario: Sequential task reuse
- **WHEN** a later visit qualifies for the same task-local reusable session
- **THEN** it uses that native session only after the previous operation is settled and the binding is verified

#### Scenario: Native session exists after an uncertain crash
- **WHEN** the session file survives but the last operation's acceptance or completion cannot be established
- **THEN** the adapter reports uncertainty instead of treating file existence as permission to resend the prompt

### Requirement: Pi quiescence and controlled continuation
Pi stop handling SHALL close queued follow-up admission, request cancellation, and establish session and managed-work quiescence before reporting suspension. Reconciliation SHALL preserve effective pauses. Continuation SHALL use the original visit, operation and native session only after evidence permits it; it SHALL NOT blindly resend a possibly accepted prompt or turn cancellation into successful completion.

#### Scenario: Queued follow-up during pause
- **WHEN** pause arrives while Pi has steering or follow-up work queued
- **THEN** the adapter clears or otherwise closes that admission before completing cancellation and does not allow a follow-up to start after suspension

#### Scenario: Client cancellation precedes backend stop
- **WHEN** a recovery client future is dropped while Pi or its managed work remains active
- **THEN** the independent stop path can still address the original operation and does not claim quiescence from the dropped future

#### Scenario: Proven suspended visit resumes
- **WHEN** explicit resume is allowed and the original operation is proven quiescent and continuable in its bound Pi session
- **THEN** a correlated continuation retains that visit, operation, context and session without allocating a fresh workflow visit or replaying completed receipts

#### Scenario: Reconciliation is not resume
- **WHEN** a durably paused run is inspected or its controller is replaced repeatedly
- **THEN** Pi is not reactivated merely because the runner temporarily enters reconciliation
