# Issue-tracker workflow triggers

## Why

Every workflow needs a starting trigger. This change adds issue-tracker triggers as an available option for a workflow starting point: users define which issues should start their workflow, and ADM starts it when those criteria are met.

## What Changes

- **Declare starting triggers in the workflow.** Manual invocation and issue-tracker triggers are available options. A workflow can declare either or both; manual invocation is not implicitly enabled.
- **Define matching criteria.** One issue-tracker trigger can combine conditions with AND/OR, such as `open AND (ready OR urgent)`. A match starts the workflow with the triggering issue available as input.
- **Share tracker connections.** Connection details stay in `project.toml`. A factory can configure multiple trackers, workflows can share connections, and one workflow can have triggers against different trackers.
- **Configure backlog handling.** By default, issues already matching at ADM startup do not start workflows. This applies on first startup and restart. Workflow settings override project settings, which override ADM's built-in default.
- **Respond to new matches.** An older issue becoming eligible counts as a new match. Remaining eligible across polls does not repeatedly start the workflow. Leaving and then re-entering the matching state normally starts it again; the workflow definition can configure this behavior.
- **Leave work policy to the author.** A workflow can interact with any configured tracker, not just the one that triggered it. Claims, completion, and handling initial or subsequent work belong in user-defined workflows—not an ADM issue lifecycle or a special rerun operation. Authors can use different workflows, branches in one workflow, or another arrangement.
- **Provide foreground library execution.** The library polls explicitly configured real tracker integrations and starts workflows through the existing runner. Automated tests and a runnable example use fake transports; a functional CLI is not required for this delivery.

Execution history is not an additional eligibility filter. With backlog processing enabled, ADM evaluates the trigger criteria without excluding issues because a previous workflow worked on them. This does not remove the need to durably track an individual activation so an interrupted startup can recover safely.

Polling can miss changes between checks. Webhooks and external event intake remain roadmap follow-ons. Further trigger types are future scope; this change does not make issue tracking a requirement for all workflow starting points.

## Capabilities

### New Capabilities

- `workflow-triggers`: Declared starting triggers, Boolean issue criteria, backlog and re-entry settings, foreground polling, workflow input, and durable activation recovery without an imposed work lifecycle.

### Modified Capabilities

- `factory-configuration`: Validate and freeze workflow trigger declarations, project defaults and connection references, with an explicit format revision that preserves earlier factory snapshots.

## Impact

Extend the Python declaration API, Rust factory model, format validation, tracker read integration, and runner composition. Add durable observation/activation state, inspection, documentation, and multi-tracker acceptance tests. Definition loading and validation remain offline and side-effect-free.

A functional CLI, TUI, built-in detached service, distributed ownership service, general trigger plugin system, and repository isolation are outside this change. Workflow authors remain responsible for their work-claiming mechanisms and harness tools, credentials, and permissions.
