# Tasks

All tasks require separate implementation authorization. The groups order implementation; they do not reduce the all-six provider scope. Update the scenario checklist as each group's tests land. No standalone issue CLI, live harness/command adapter, automatic coordination, or production run frontend is included.

## 1. Common contracts and compatibility foundation

- [x] 1.1 Add typed operation, qualified-reference, patch, page, capability-evidence, result, and error contracts under `src/issues/`; verify serialization/schema tests cover every operation, fixed outcome, unsupported fields, omitted versus cleared values, native IDs, and blocking direction.
- [x] 1.2 Capture genuine version-1 factory/run fixtures using the committed pre-change implementation; verify their provenance, canonical bytes, fingerprints, and interrupted-run traces are recorded before altering serialization.
- [x] 1.3 Add explicit version-1/version-2 factory and run wire dispatch without reserializing legacy data into a new shape; verify captured legacy fingerprints, unknown-version rejection, and original snapshot inspection tests.
- [x] 1.4 Start `docs/issue-tracker-operations.md` and an archive-safe issue scenario checklist; document the direct-step boundary, operation vocabulary, version policy, agent-tool responsibility, and planned test locations, verified against the delta scenario inventory.

## 2. Offline configuration and first-class workflow declarations

- [x] 2.1 Extend `src/sources.rs` and `src/loader.rs` for strict version-2 named provider settings and frozen credential references; verify all six configuration shapes, invalid keys/scopes, inline-secret rejection, multiple connections, and unchanged version-1 loading.
- [x] 2.2 Add the inert `issue` builder and owned graph variant with operation-specific input/target schemas; verify Monty returns issue data without callbacks, command generation, or a retained interpreter, and version-1 use is rejected.
- [x] 2.3 Extend graph validation and pure outcomes for issue nodes, context selectors, request/result path declarations, and all required routes; verify missing/extra outcomes, conflicting argument sources, unknown trackers/operations, task-selector misuse, and generic output-expression rejection.
- [x] 2.4 Extend CLI sentinels and factory tests for issue declarations; verify `adm factory validate` needs no credentials/tools/runtime files, performs no network/process/store effects, and still rejects an unsupported `adm run` command.
- [x] 2.5 Document the exact builder/settings/input/outcome schemas with a structurally valid version-2 example; verify it loads offline and the original version-1 example remains valid.

## 3. Durable issue journal and store invariants

- [x] 3.1 Add the version-2 SQLite schema and typed prepared-request/binding records without altering version-1 stores; verify unknown-schema failure, both store versions, writer/revision checks, and legacy interrupted-run reopen tests.
- [x] 3.2 Add coordinator-owned transactional Prepared and MayHaveStarted journal transitions with immutable request fingerprints; verify before/during/after-commit faults preserve the distinction between never released and possibly sent calls.
- [x] 3.3 Persist immutable typed results, safe diagnostics, artifact publication state, and final completion references; verify duplicate/conflicting results and atomic receipt/route/counter/archive invariants under injected commit failures.
- [x] 3.4 Extend read-only inspection and guarded reconciliation evidence records with operation/visit/epoch/revision attribution; verify offline inspection never queries a tracker, stale/foreign evidence is rejected, and matching remote fields cannot prove prior execution.
- [x] 3.5 Document the issue journal, evidence trust boundary, format compatibility, and failure stages in the run-state guide; verify each documented stage maps to an executable store test.

## 4. Direct runner execution and file handoffs

- [x] 4.1 Add direct issue request/completion dispatch and an explicitly constructed issue/delegating execution mux; verify an issue-only workflow runs without command/harness adapters and fake issue execution never falls back to live providers.
- [x] 4.2 Add explicit version-2 proposal/task issue bindings with branch-local capture; verify missing bindings wait, opaque TaskIds are never parsed, sibling targets stay isolated, and query results do not select/claim tasks automatically.
- [x] 4.3 Add bounded asynchronous runtime-request preparation with safe workspace-relative reads and durable capture; verify missing/malformed/duplicate-key/oversized inputs, symlink/traversal rejection, conflicting targets, and file edits after preparation.
- [x] 4.4 Add visit-attributed result artifact projection and a successor barrier after result persistence; verify no-symlink publication, identity/digest collision checks, safe path substitutions, publication failure, and restart without another provider call.
- [x] 4.5 Integrate issue stages with global capacity, runtime charging, pause, expiry, and shutdown; verify bounded mixed/parallel work, cancellation delay accounting, and unresolved remote effects cannot be acknowledged as a quiescent pause or bypassed by a handler.
- [x] 4.6 Add uninterrupted-versus-restart runner traces at preparation, send-release, result, artifact, and completion boundaries; verify safe same-identity dispatch before release, conservative uncertainty after release, duplicate receipt handling, and at-most-once local advancement.
- [x] 4.7 Document library construction, bindings, artifact recovery, and explicit reconciliation with fake-driven examples; verify examples use first-class issue nodes and do not configure agent tools, create automatic lifecycle actions, or depend on unimplemented command adapters.

## 5. Shared bounded transports and credentials

- [x] 5.1 Add an explicit credential port and opt-in environment-reference resolver; verify missing credentials fail before send, rotation preserves frozen destinations, and resolved values cannot enter requests, snapshots, logs, receipts, or artifacts.
- [x] 5.2 Add the bounded HTTP/TLS transport and fake transport with locked MSRV-compatible dependencies; verify origin/base-path scoping, redirect rejection, TLS verification policy, authenticated pagination validation, deadlines, byte limits, and zero automatic retries.
- [x] 5.3 Add the bounded native-process port using explicit argv/cwd/environment and embedding-provided process scope; verify option/shell injection resistance, closed stdin, executable/version errors, output bounds, timeout/cancellation uncertainty, and refusal without required process containment.
- [x] 5.4 Add shared provider response classification/redaction and per-connection concurrency/request budgets; verify echoed-secret removal, safe 401/403/404/409/429 handling, GraphQL partial errors, unknown mutation effects, and no fabricated empty/success results.
- [x] 5.5 Document transport defaults, native-tool safety prerequisites, credentials, and sandbox limitations; verify the documented limits match tests and no setup path performs install/init/login/server-start or Git commit/push.

## 6. Backlog.md integration

- [x] 6.1 Capture v1.57.4 source/protocol provenance and implement bounded JSON list/search/get plus metadata/capabilities; verify envelope versions, native configuration, pagination windows, direct versus derived dependencies, and refusal of unsafe auto-commit/remote-operation settings.
- [x] 6.2 Implement native create/update/transition and exact title/description/label/assignee semantics; verify pinned argv/plain-created-ID parsing, JSON verification reads, single-call mutation behavior, and lost/unparseable create output becomes uncertain without replay.
- [x] 6.3 Implement native comment listing/addition and supported relationship reads/operations; verify reserved delimiters fail before mutation, no description/notes substitution, and incremental dependency add/remove is explicitly unsupported when the native contract only replaces the list.
- [x] 6.4 Add Backlog.md to the shared basic conformance suite and provider support guide; verify its basic fixture passes via fake process transport with no installed CLI and document version, settings, mutation evidence, and optional-feature limitations.

## 7. Beads integration

- [x] 7.1 Capture v1.4.0 protocol/topology provenance and implement JSON list/search/get plus metadata/capabilities; verify explicit store scoping, no ancestor selection, supported embedded mode, and server/proxy preflight without auto-start or initialization.
- [x] 7.2 Implement create/update/transition and supported labels/assignee changes; verify native states and omission semantics, JSON result attribution, no auto-continue/claim-next flags, and uncertain tool failures do not replay writes.
- [x] 7.3 Implement comments and native dependency/related-link operations; verify blocking direction, parent-versus-prerequisite distinction, and no invocation of claim/ready/heartbeat/reclaim/sync or repository Git operations.
- [x] 7.4 Add Beads to shared basic conformance and the provider guide; verify its basic fixture passes with a fake process port and document embedded/server prerequisites, storage-commit distinctions, hook/process risks, and unavailable ownership guarantees.

## 8. GitHub Issues integration

- [x] 8.1 Implement REST list/search/get and metadata/capabilities against the documented API-version baseline; verify repository qualification, API ID versus issue number, Link pagination, PR exclusion, filter validation, and missing-or-inaccessible diagnostics.
- [x] 8.2 Implement create/update/native transition and supported label/assignee patch forms; verify exact request/response fixtures, preservation of omitted fields, unsupported-field preflight, permission/conflict/rate-limit classification, and uncertainty without mutation retries.
- [x] 8.3 Implement issue comments and conditionally supported dependency/sub-issue APIs; verify endpoint feature evidence, native ID conversion, blocking direction, parent-child separation, and no relationship emulation.
- [x] 8.4 Add GitHub to shared basic conformance and the provider guide; verify the basic fixture through fake HTTP, no `gh`/login dependency, explicit API/version/scope documentation, and no automatic issue closure or harness authentication.

## 9. Linear integration

- [x] 9.1 Capture the official schema excerpt revision/digest and implement team-scoped GraphQL list/search/get and metadata; verify cursors, native team/state/user/label IDs, API-key versus bearer headers, and typed handling of HTTP-200 GraphQL errors.
- [x] 9.2 Implement issueCreate/issueUpdate/native state transitions and supported label/assignee patches; verify mutation success flags, required result data, null versus omission, rejected multi-assignee input, and partial/unknown effects requiring reconciliation.
- [x] 9.3 Implement comments and supported blocks/related/parent relationships; verify schema fixtures, relation IDs/direction, and duplicate/merge semantics are not silently exposed as an ordinary related link.
- [x] 9.4 Add Linear to shared basic conformance and the provider guide; verify the basic fixture through fake HTTP and document native state/authentication differences without injecting Linear MCP/tools into any harness.

## 10. GitLab Issues integration

- [x] 10.1 Implement REST-v4 project-scoped list/search/get and metadata/capabilities; verify project path encoding versus ID, issue IID versus global ID, pagination, native filter semantics, and self-managed origin configuration.
- [x] 10.2 Implement create/update/native transitions and supported label/assignee changes; verify omitted/clear/replace fields, explicit closed/reopened requests, permissions/validation/rate limits, and no label-based approximation of workflow state.
- [x] 10.3 Implement notes-based comments and native related/blocks/is-blocked-by links; verify issue-link IDs, blocking direction, system-note metadata, and version/edition/permission limitations without hidden fallback writes.
- [x] 10.4 Add GitLab to shared basic conformance and the provider guide; verify the basic fixture through fake HTTP for configured hosted/self-managed origins and document capabilities without claiming account/tier-wide live verification.

## 11. Gitea Issues integration

- [x] 11.1 Capture pinned release-1.24 API excerpts and implement REST-v1 list/search/get plus metadata/capabilities; verify repository/index/API-ID distinctions, pagination, PR exclusion, and no assumptions from newer next/Forgejo APIs.
- [x] 11.2 Implement native create/update/state transitions and supported labels/assignees; verify exact schema fixtures, field preservation, safe error classification, and no mutation replay after ambiguous connection loss.
- [x] 11.3 Implement native comments and dependency operations; verify dependency endpoint support/direction, qualified references, and explicit unsupported results for unavailable relationship kinds without comment/label emulation.
- [x] 11.4 Add Gitea to shared basic conformance and the provider guide; verify the basic fixture through fake HTTP and document supported baseline, explicit API origins, and optional features.

## 12. Integrated acceptance and plan verification

- [x] 12.1 Complete the archive-safe scenario checklist and coverage tests for all five delta files; verify every named scenario resolves to executable tests and coverage checks continue to resolve the active change or its unique archive.
- [x] 12.2 Run cross-provider/runner acceptance with named connections, fake mixed agent/issue branches, native status differences, every structured outcome, secret redaction, and crash/artifact recovery; verify all six providers pass basic conformance and no implicit ownership/harness/lifecycle behavior occurs.
- [x] 12.3 Reconcile README, roadmap, configuration/workflow/runner guides, and the complete version-2 example with actual implemented support; verify offline example validation, legacy example/runner compatibility, correct harness terminology, and explicit remaining production/coordination boundaries without overwriting unrelated primary-checkout edits.
- [x] 12.4 Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, both example validators, and strict active/main OpenSpec validation; record results and any explicitly opted-in sandbox smoke evidence separately, never claiming skipped live checks passed.

## 13. Authorized verification corrections

The user authorized correcting C1, W1, and W2 from `verification-report.md`, without relaxing the agreed requirements or archiving the change.

- [x] 13.1 Fix C1 by sharing GitLab quick-action text preflight across supplied create/update descriptions and notes; verify status-changing, field-changing, CR-obfuscated, and fenced commands are rejected before HTTP without rewriting safe literal Markdown, and document native template boundaries.
- [x] 13.2 Fix W1 by rejecting Backlog.md comment bodies changed by native normalization before mutation; verify indented Markdown, edge whitespace, and CRLF cases fail without writes while faithful Markdown is appended and verified exactly.
- [x] 13.3 Fix W2 with Beads-adapter missing-executable/prestarted-server regressions that assert actionable failures and no install/init/server-start/fallback, and map the scenario to this evidence.
- [x] 13.4 Rerun focused/full tests, strict formatting/Clippy, examples, active/main OpenSpec validation, and correction verification; update the evidence/report honestly without claiming live checks or archiving.

## Workflow follow-up

- Present implementation and scenario evidence for review before archive; resolve all critical discrepancies against the agreed plan.
- Run the OpenSpec verification workflow, then archive only after the project's separate completion/authorization requirements are satisfied.
