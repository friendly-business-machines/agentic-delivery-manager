# workflow-triggers Specification

## Purpose

Provide issue-tracker triggers as an available option for a workflow starting point alongside declared manual invocation, while leaving work selection policy and issue lifecycle decisions to workflow authors.

## Requirements

### Requirement: Declared workflow starting triggers
Every workflow in the trigger-aware definition format SHALL declare at least one starting trigger. Manual invocation and issue-tracker triggers SHALL be supported options, separately or together. A trigger SHALL start its owning workflow at the declared graph entry; it SHALL NOT select another workflow or supply executable Python callbacks.

#### Scenario: Manual invocation is explicitly available
- **WHEN** a workflow declares a manual starting trigger and an embedding explicitly invokes it
- **THEN** ADM starts that workflow without requiring issue polling or a tracker connection

#### Scenario: No implicit manual starting trigger
- **WHEN** a workflow declares only an issue-tracker trigger
- **THEN** the trigger service does not expose manual invocation for that workflow merely because manual invocation is a supported trigger type

### Requirement: Shared connections and workflow-owned criteria
Issue-tracker triggers SHALL reference named connections in `project.toml` and declare their criteria in the workflow definition. A workflow SHALL support multiple tracker sources, and workflows SHALL be able to share connections. ADM SHALL NOT impose a one-issue-to-one-execution relationship across the author's declarations.

#### Scenario: Shared tracker with different workflows
- **WHEN** delivery and review workflows reference one GitHub connection with different trigger criteria
- **THEN** each workflow evaluates its own criteria and starts from its own matching triggers

#### Scenario: Multiple tracker sources
- **WHEN** a workflow declares GitHub and Linear starting triggers
- **THEN** either source can start the workflow with its own qualified issue input

### Requirement: Boolean issue criteria
A single issue-tracker trigger SHALL support bounded nested AND/OR combinations of supported issue conditions. An issue satisfying multiple alternatives in that expression SHALL constitute one match of that trigger, not a separate match for every satisfied alternative. Unsupported conditions SHALL be reported rather than ignored or approximated.

#### Scenario: One trigger with alternative labels
- **WHEN** the criterion is `open AND (ready OR urgent)` and an open issue has both labels
- **THEN** the expression produces one positive match for that trigger

#### Scenario: Unsupported condition
- **WHEN** an integration cannot faithfully evaluate a declared condition
- **THEN** that trigger reports the unsupported condition without silently broadening or weakening the expression

### Requirement: Default backlog handling
By default, issues already matching during startup discovery SHALL NOT activate issue-tracker triggers. This SHALL apply at first startup and restart. After startup discovery, newly observed matches SHALL be eligible. Issue creation time SHALL NOT be required: an older issue newly meeting the criteria SHALL qualify.

#### Scenario: Existing match at first startup
- **WHEN** an issue already matches during startup discovery with default backlog settings
- **THEN** ADM records its matching state without starting the workflow for that backlog item

#### Scenario: Match appeared while ADM was stopped
- **WHEN** an issue becomes eligible while ADM is stopped and still matches when ADM restarts with default backlog settings
- **THEN** it is handled as startup backlog rather than automatically caught up from previous observations

#### Scenario: Existing issue becomes eligible after startup
- **WHEN** an older issue did not match at startup and a later successful poll finds it newly matching
- **THEN** ADM can start the workflow for that issue regardless of its creation date

### Requirement: Configured backlog handling and precedence
Backlog handling SHALL be overridable in `project.toml` and workflow definitions. An explicit workflow value SHALL take precedence over the project value, which SHALL take precedence over ADM's built-in default. With backlog processing enabled, ADM SHALL evaluate matching issues without excluding them because of prior workflow executions.

#### Scenario: Workflow overrides project backlog policy
- **WHEN** project settings include backlog but a workflow overrides that setting to ignore it
- **THEN** that workflow ignores startup backlog while a workflow inheriting the project setting processes its matching backlog

#### Scenario: Previously executed issue still meets the criteria
- **WHEN** backlog processing is enabled and a matching issue was involved in an earlier execution
- **THEN** the prior execution does not disqualify the issue from the trigger

### Requirement: Observed matching transitions
An unchanged positive match across polls SHALL NOT by itself start additional executions. By default, an observed nonmatch followed by an observed match SHALL activate the trigger again; this re-entry behavior SHALL be configurable in the workflow definition. A failed, incomplete, or unauthorized read SHALL NOT be treated as proof of nonmatching.

#### Scenario: Unchanged issue across polls
- **WHEN** successive successful polls continue to observe an issue matching the same trigger
- **THEN** remaining matched does not repeatedly activate that trigger

#### Scenario: Re-entry under default behavior
- **WHEN** ADM observes a matching issue, then observes it cease matching, and later observes it matching again
- **THEN** the new observed match can start another execution without a special rerun operation or a required prior terminal result

#### Scenario: Workflow disables re-entry activation
- **WHEN** a workflow configures its trigger not to activate on observed re-entry
- **THEN** that setting governs re-entry rather than ADM applying the default behavior

### Requirement: Foreground polling with explicit real integrations
The library SHALL support an explicitly started foreground polling controller with explicitly supplied real tracker integrations and runner capabilities. Its verification SHALL use isolated fake transports by default. Loading or validating definitions SHALL NOT poll, resolve credentials, create execution state, or start workflows. A functional CLI SHALL NOT be required by this capability.

#### Scenario: Real integration composition
- **WHEN** an embedding supplies a configured tracker read integration, credentials and conformant runner capabilities
- **THEN** foreground polling can start the selected trigger's workflow without requiring a fake-only discovery path

#### Scenario: Offline validation
- **WHEN** a factory containing manual and issue-tracker triggers is validated with live tools installed
- **THEN** validation remains side-effect-free and activates neither trigger type

### Requirement: Bounded and honest polling
Polling SHALL bound time, concurrency, page work, expression work, observation storage and pending execution capacity. It SHALL preserve pagination and incomplete-result information, isolate failures between triggers, and report when startup discovery or matching cannot be established. It SHALL NOT promise to observe changes that occur entirely between polls.

#### Scenario: Incomplete startup discovery
- **WHEN** the integration cannot establish complete startup matching information within its bounds
- **THEN** ADM reports the affected trigger as initializing or degraded rather than misclassifying an incomplete response as an empty backlog

#### Scenario: Conditions change between polls
- **WHEN** a label is removed and re-added entirely between polls and both observations show the label present
- **THEN** ADM does not claim that it observed another matching transition

#### Scenario: One tracker fails
- **WHEN** one trigger's tracker read fails while another trigger can be evaluated
- **THEN** ADM reports the failed read without inventing nonmatches or preventing the healthy trigger from progressing within its limits

### Requirement: Preserved starting input
Before workflow dispatch, ADM SHALL durably retain the starting trigger identity and any qualified triggering issue reference. That context SHALL be available to the author's declared workflow interactions and survive recovery. ADM SHALL NOT infer task/proposal roles, another connection's issue identity, tracker relationships or business actions from that reference.

#### Scenario: Similar identifiers from different trackers
- **WHEN** two starting contexts refer to issues with the same display number on different trackers
- **THEN** each execution retains its correct connection, provider scope and native issue identity

#### Scenario: Author chooses cross-tracker interactions
- **WHEN** a workflow started from one tracker explicitly declares interactions with another configured tracker
- **THEN** the starting source does not prohibit those interactions or cause implicit linking or synchronization

### Requirement: Durable activation recovery rather than issue exclusion
ADM SHALL durably attribute each accepted activation to its execution before dispatch. Recovering that activation SHALL retain its identity and frozen starting input instead of dispatching a replacement execution. Distinct activations permitted by trigger settings SHALL NOT be collapsed because they concern the same issue or because earlier work is running or complete.

#### Scenario: Interrupted execution startup
- **WHEN** an activation commits but the process stops before its execution store is ready
- **THEN** recovery continues that same activation without allocating a replacement execution for the interrupted startup

#### Scenario: Another activation while earlier work is running
- **WHEN** configured trigger behavior produces another activation for an issue whose earlier execution is still active
- **THEN** prior activity alone does not disqualify it; ordinary resource bounds still apply and claiming work remains the author's responsibility

#### Scenario: Storage cannot commit
- **WHEN** a detected match cannot be durably accepted because storage fails
- **THEN** ADM does not dispatch from uncommitted state or report that the execution durably started

### Requirement: No imposed issue lifecycle or rerun operation
Trigger processing SHALL NOT claim, assign, transition, close or synchronize issues or classify work as first-run versus subsequent-run. Those decisions SHALL remain in user-defined criteria and workflow actions. This change SHALL NOT introduce a special rerun operation or restrict authors to manual invocation for subsequent work.

#### Scenario: Author defines subsequent work separately
- **WHEN** the author handles initial and subsequent work through separate workflows or branches within one workflow
- **THEN** ADM executes that configuration without inserting a rerun stage, checking an ADM completion classification or imposing issue ownership

### Requirement: Inspection and shutdown preserve evidence
Read-only inspection SHALL expose effective settings, startup discovery state, observed matching state, accepted activations and recovery blocks without querying trackers. Shutdown SHALL stop new polls and activation acceptance and apply existing runner stop/reconciliation rules to accepted executions. Diagnostics SHALL NOT retain resolved credentials.

#### Scenario: Stop during an in-flight poll
- **WHEN** shutdown is requested before a poll result is accepted
- **THEN** the late result cannot create another activation and accepted work retains its recovery evidence

#### Scenario: Offline inspection
- **WHEN** the controller's durable state is inspected without credentials
- **THEN** its committed observations, activation references and uncertainty are visible without tracker access or workflow dispatch
