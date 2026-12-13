# Proposal

## Why

Users need their prescribed workflows to operate on their chosen issue tracker, not adopt a Beads-specific delivery lifecycle. ADM currently has no live issue operations; first-class workflow steps should invoke tracker integrations directly while leaving agent-side tracker tools to the user's harness configuration.

## What Changes

- Add first-class issue-operation steps to the data-only workflow declarations, with Rust-owned direct integrations for Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues, and Gitea Issues. All six are in this proposed change, not placeholder implementations. Do not implement these steps as ordinary command nodes, nested `adm issue` invocations, or shell wrappers.
- Propose a practical initial vocabulary: metadata/capabilities; paginated list/search and get; create and field updates; status transitions including explicit close/reopen where native; list/add comments; label and assignee changes; list/add/remove supported relationships and dependencies. Preserve native statuses and identifiers; report unsupported operations and fields rather than silently approximate them.
- Let each step declare its tracker operation and inputs, with structured outcomes that distinguish success, unsupported operations, conflicts, and failures. Workflow authors prescribe the routes; uncertain external effects must block unsafe advancement rather than become an ordinary retryable failure.
- Keep Python construction inert and execute operations through the Rust/Tokio runner. Extend frozen declarations, nonsecret connection configuration, dispatch identities, receipts, inspection, and reconciliation for issue operations. Resolve credentials only at execution; never capture their values in factory snapshots or persisted requests.
- Keep factory validation offline and independent of installed tracker tools, credentials, or network access. The exact declaration syntax, configuration layout, input/result handoff model, and format-compatibility policy remain detailed-design decisions, not confirmed requirements for a general node-output binding system.
- Keep the workflow author in control of operations and sequencing. No automatic task selection, ownership/leases, issue completion, progress posting, dependency scheduling, or synchronization between trackers.
- Document that users supply agent-side tools, permissions, authentication, and harness setup. ADM will not install/inject MCP servers, translate agent tool calls, or make tracker tools available merely because an ADM connection exists.

## Capabilities

### New Capabilities

- `issue-tracker-operations`: Explicit, capability-aware issue operations, six direct provider integrations, native identifiers/statuses, bounded transports, credential handling, and honest failure/uncertainty reporting.

### Modified Capabilities

- `workflow-definition`: Add first-class inert issue-operation declarations and structured outcome routes; generalize Beads-specific handoff wording without imposing an issue lifecycle. Preserve the existing command contract; explicitly resolve any proposed change to the current prohibition on node-output payloads/input-binding expressions during design.
- `factory-configuration`: Validate and capture issue-operation declarations and nonsecret tracker settings without live tracker access, keeping runtime credentials outside definition evaluation.
- `delivery-execution`: Dispatch issue operations directly through tracker integrations, preserve branch-local contexts and prescribed routes, and coordinate cancellation without claiming that cancellation reverses remote effects.
- `local-run-state`: Persist resolved issue-operation intent and evidence under stable visit/operation identities, preserve frozen settings, and reconcile interruptions without blindly repeating mutations.

## Impact

- Expected new `src/issues/` integration modules plus changes to `src/declaration_api.py`, the owned graph model, configuration loading/validation, runner dispatch, and durable operation records. These are planning artifacts only; no implementation is authorized yet.
- Frozen factory and run-store representation changes need an explicit compatibility policy. Do not promise unchanged fingerprints or silently reinterpret existing saved runs.
- Proposed HTTP/TLS transport for GitHub, Linear, GitLab, and Gitea; bounded native-tool adapters for user-installed `backlog` and `bd`. Calling a tracker's own supported tool inside its adapter is distinct from wrapping a workflow step in a nested ADM CLI command. Exact supported versions and transport behavior require verified contracts. No automatic installation, initialization, login, commit, push, or server start.
- Definition/validation tests, provider contract fixtures, fake HTTP/process tests, runner routing/cancellation/restart tests, optional explicitly enabled sandbox smoke tests, an issue-operations guide/example, and README/roadmap wording updates.
- Issue steps do not depend on live command or harness adapters. Compose through the existing injected execution boundaries, without changing agent/command behavior or adding a production `adm run` frontend in this change. Automatic coordination and replacement-attempt guarantees remain separate future work.
- Confirmed direction: first-class direct issue operations, user-controlled workflow policy, six requested trackers, and user-managed agent-side tools. The user delegated the initial operation set; all-six delivery in one change and the detailed transport, syntax, configuration, and compatibility choices are proposals for review, not earlier product confirmations.
