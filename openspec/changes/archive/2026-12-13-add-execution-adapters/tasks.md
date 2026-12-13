# Tasks

Implementation was separately authorized. Checkboxes track implemented and verified work; the conditional deployment smoke can instead be explicitly recorded as uncertified. The proposed first delivery implements Pi, commands and the library human gateway, not the remaining nine harness adapters. The required execution-scope provider is an explicit embedding boundary; no permissive native-process default or portable isolation engine is included.

## 1. Adapter contracts and termination facts

- [x] 1.1 Extend ephemeral dispatch contracts with frozen declared outcomes and canonical immutable launch/request digests; test that context, skills, session, lineage, model, policy and cwd changes are refused while a valid replacement epoch retains the operation identity.
- [x] 1.2 Define versioned capability/support profiles and the required execution-scope/credential-provider seams; test missing scope, unsupported host/profile and absent adapter failures without side effects, and retain arbitrary nonempty harness IDs in structural validation.
- [x] 1.3 Add explicit attributable command-signal termination without changing legacy numeric exit or launch-error meanings; test serialization, malformed variants and pure mapping to `exited_nonzero` without synthetic numeric codes.
- [x] 1.4 Document the public contracts, trusted scope-provider responsibilities and ten-target pending/implemented distinctions; verify the documented inventory contains all ten families, treats Grok Build/formerly Cursor as one, and advertises no researched-only adapter as dispatchable.

## 2. Durable format compatibility and adapter evidence

- [x] 2.1 Add strict v1/v2 run inspection and explicit exclusive atomic write migration, with new writable stores using v2; use real v1 fixture bytes and failure injection to verify unchanged frozen definitions, histories, runtime, counters, questions and logical progress before/after migration.
- [x] 2.2 Implement the separately versioned private per-run adapter journal with exclusive ownership and a bounded native-thread writer; test corruption, missing expected journals, unsupported versions, private paths, worker teardown, second-writer refusal and operation with a one-thread Tokio blocking pool.
- [x] 2.3 Persist immutable native session/process/scope and launch bindings plus pre-effect admission states; fault-inject before/after admission and native acceptance, proving never-started only from an intact registered journal and reporting unknown for ambiguous launch or replaced/PID-reused identities.
- [x] 2.4 Persist complete receipts before delivery, retain them through lost/negative acknowledgements, and mark acknowledged revisions separately; test runner-commit and journal-commit failures including lost acknowledgement and exact duplicate replay without a second transition.
- [x] 2.5 Document format versions, explicit migration, private evidence retention and safe rollback limits; verify read-only inspection never migrates/creates a journal and older-reader fixtures reject v2 rather than downgrade it.

## 3. Owned operation service and bounded transport

- [x] 3.1 Implement the owned service behind cancellable port clients with bounded operation/session counts and reserved stop-control capacity; test that dropping start/inspect/reattach futures leaves original-key stop authority and evidence ownership intact.
- [x] 3.2 Enable pinned Tokio process/I/O features and implement correlated JSONL transport with continuously drained stderr/stdout; add executable-fixture tests for LF/CRLF, embedded Unicode separators, out-of-order responses, EOF, parse errors and truncated/oversized records.
- [x] 3.3 Enforce validated output/request/queue/resource bounds and pre-admission connection retry deadlines; test stdout/stderr floods, full completion channels, cancellation during backoff and no repeated prompt/process admission after ambiguous acceptance.
- [x] 3.4 Integrate the required execution-scope provider and distinguish quiescence from resumability; test active descendants, queued/autonomous work, missing scope proof, PID reuse, post-turn activity and nonresumable interruption without fabricating suspension or killing an unrelated process.
- [x] 3.5 Document transport limits, failure diagnostics, scope-provider integration and owned-service shutdown; verify examples account for both runner-store release and backend quiescence rather than equating one with the other.

## 4. Whole-workflow preparation and frozen resources

- [x] 4.1 Implement explicit live preparation over the selected frozen graph, including later branches and limit/runtime handlers; test all-or-no-dispatch preflight for unavailable adapters, incompatible versions/capabilities and changed executable/cwd/profile identity at admission.
- [x] 4.2 Resolve explicit model, tool authority and credential references into an isolated child environment; test missing credentials, no interactive login/install/update, no ambient executable customization, no credential values in argv/profile/normal diagnostics, and no permission escalation from skill metadata.
- [x] 4.3 Materialize only selected frozen skill bytes with private/no-follow contained paths and bounded storage; test empty selection, altered/deleted sources, binary resources, traversal, absolute paths, symlink replacement, Unix literal-backslash collisions, unrepresentable host paths and absence of inferred execute bits/script execution.
- [x] 4.4 Verify the Pi native skill inventory against the frozen selection before prompting; test ambient user/project/package skills, duplicate/shadowed names and unexpected native inventory without silently broadening availability.
- [x] 4.5 Document explicit construction and authority/resource isolation with a compiling library example; verify factory validation and read-only inspection do not probe executables, create journals, prepare resources or invoke credential/network callbacks even when live configuration exists.

## 5. Pi RPC integration

- [x] 5.1 Implement version/capability checks and the initial Pi native RPC profile against the documented 1.6.1 baseline; retain version/source-matched protocol fixture provenance and test refusal of missing settlement/resource/control features before workflow prompts.
- [x] 5.2 Submit frozen instructions plus explicit context and outcome framing through correlated prompt requests, subscribing before admission; test fast completion, accepted/queued/handled dispositions, stale messages and `agent_end` followed by further automatic work without premature completion.
- [x] 5.3 Validate exactly one bounded final outcome envelope from the correlated authoritative assistant result, then await settlement/scope proof; test duplicate/unknown keys, multiple/partial/fenced results, wrong operation/visit, undeclared outcomes, prior cached assistant text and generic native success without a result.
- [x] 5.4 Bind owned Pi session IDs/paths durably and enforce fresh versus task-local reusable sessions; test parallel task/lineage isolation, sequential reuse, preserved interrupted bindings and refusal to infer completion from a surviving session file.
- [x] 5.5 Replace key-only inspection/stop APIs directly with epoch-bearing requests and synchronously generation-bound owned futures; update the runner, fakes and all adapter layers without compatibility shims. Implement admission closure, queue clearing, cancellation/retry stopping and independently observable Pi quiescence; test stale epochs and deferred old controls before backend effects, delayed abort, cancellation/completion races, stalled inspectors, storage failure, late output and repeated controller replacement of effective automatic/administrative pauses.
- [x] 5.6 Implement evidence-permitted original-session continuation with a separately journaled continuation attempt, positive surviving original-input/history-or-retained-state evidence, and retirement/fencing of prior-generation native controls before handoff; only then advertise Pi resumability. Test unchanged visit/operation/context/session, rejection of header-only history, no blind original-prompt replay and unknown handling after lost continuation acceptance.
- [x] 5.7 Document supported Pi profile/configuration, disabled ambient resources, session/continuation semantics and known limitations; verify the library example compiles and deterministic tests require neither installed Pi nor model credentials.

## 6. Real command adapter

- [x] 6.1 Execute literal declared argv through the operation service and required scope in the explicit cwd/environment; use harmless child fixtures to verify spaces/metacharacters, explicit-shell-only interpretation, executable resolution, and one launch-error receipt with no retry.
- [x] 6.2 Translate real numeric exits and attributable unsolicited signals through the versioned termination contract; test zero/nonzero routes, raw signal preservation and once-only receipt application without labeling post-launch death as launch failure.
- [x] 6.3 Journal ADM-induced interruption separately and refuse restart of terminated nonresumable commands; test stop/exit races, missing quiescence proof, controller death and repeated resume without a second invocation or invented outcome.
- [x] 6.4 Document command authority, literal argv, no automatic retry and the difference between administrative interruption and mechanical completion; verify examples and tests make no business-success, rollback or exactly-once-effects claim.

## 7. Library human gateway

- [x] 7.1 Expose pending-question snapshots with revision/run/question/visit/choice identities from committed runner state; test restoration of the original question and completed siblings without a second question store or new workflow nodes.
- [x] 7.2 Submit explicit choices through the existing durable control path; test commit failure, lost acknowledgement, duplicates/stale IDs, invalid choices, EOF/disconnection and human-only/overlapping-work timing without implicit approval or double advancement.
- [x] 7.3 Document and compile an embedding example for pending input and durable submission; verify the gateway is not advertised as a full interactive frontend, harness-permission UI, TUI or `adm run` command.

## 8. Integrated acceptance and support evidence

- [x] 8.1 Compare uninterrupted and replacement traces for a frozen task/parallel/human/limit workflow using the Pi protocol fixture, real harmless commands, explicit contexts and an evidenced scope fixture; verify stable identities, sessions, joins, counters, runtime, outcome and unique effect admissions at intent/acceptance/receipt/join/pause/runtime-handler boundaries.
- [x] 8.2 Exercise the cross-store fault matrix and stop paths across admission, acceptance, native completion, runner acknowledgement and quiescence; re-run the archived runner's six-boundary trace and critical stalled-inspection/repeated-cap-pause regressions without weakening their assertions.
- [x] 8.3 Stress operation/session capacity, idle reusable-process retention, output/journal pressure and shutdown; verify finite retained resources, no eviction of unresolved evidence, prompt stop controls and no implicit detached service after the embedding host closes.
- [x] 8.4 Map all 62 delta scenarios to executable test references in new adapter coverage documentation and an active-or-unique-dated-archive-safe coverage test; verify duplicate/missing/ambiguous mappings fail and preserve the archived runner's independent 55-scenario map.
- [x] 8.5 Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo check --all-targets`, credential-free `cargo test --all-targets`, strict active/main OpenSpec validation, example factory validation and `git diff --check`; verify existing offline, fake and archive-safe acceptance remains intact.
- [x] 8.6 After explicit operator opt-in for credentials/model access, run the isolated real Pi profile smoke procedure with the deployment's actual scope provider; record nonsecret executable/protocol version, skill inventory, session/outcome and cancellation evidence, or keep that deployment profile uncertified rather than treating a skipped smoke as success.

**8.6 disposition:** live smoke **not performed; deployment uncertified**. At the original 39-task verification, the conditional experiment had no credential/model/spend opt-in or actual deployment scope provider. The separately approved section 9 supersedes that experiment's authorization status, not its missing evidence. The allowed uncertified branch, prerequisites and bounded evidence/report procedure are recorded in `docs/pi-profile-smoke.md`; this checkbox does not claim a passing live smoke.

## 9. Authorized OpenAI subscription smoke follow-up

- [x] 9.1 Add explicit read-only OpenAI subscription access leases with private/no-follow source checks, provider filtering, redacted diagnostics, no refresh-token copying/source mutation, and expiry refusal; verify with synthetic credentials only.
- [x] 9.2 Add the immutable low-thinking no-tools OAuth Pi profile, exact startup/state verification, private 512-token model override and secure ephemeral auth materialization/scrubbing; preserve baseline durable/session meanings and test missing/wrong policy without model calls.
- [x] 9.3 Add an explicitly opt-in disposable Docker smoke embedding from the existing pinned image, with no pulls, privileged mode, repository/socket mounts or default Docker/model calls; test control/cleanup semantics, map all 65 scenarios and re-run offline verification.
- [x] 9.4 Execute at most three short authorized OpenAI-subscription model calls with low thinking in that scope, recording actual profile/session/outcome/stop and cleanup facts, or explicit failure/inconclusive evidence without fallback or replay; never mark an unproven deployment certified.

The original 39-task report remains the pre-follow-up baseline. Follow-up result: three original prompt admissions used the approved allowance, with two real low-thinking subscription completions and an inconclusive provider-side cancellation attempt. The second completion had clean runner/service/driver teardown and sealed history; generated auth was scrubbed and owned containers/volumes removed. No further model calls are authorized by that allowance. Deployment remains uncertified; see `docs/pi-profile-smoke.md`. Offline follow-up verification passed 363 tests across 54 targets plus two doctests, with all 65 delta scenarios mapped.

## 10. Authorized verification-warning fixes

The operator requested fixes for both reproduced verification warnings; these refine the existing command-resolution and approved-source requirements, without expanding live authority or model-call allowance.

- [x] 10.1 Preserve explicit PATH search order, resolving relative and empty entries against the bound cwd; test acceptance of the selected approved file and rejection of relative/empty-entry shadowing without launching a program.
- [x] 10.2 Open the approved subscription source descriptor-relatively through no-follow retained parent directories; preserve private/owned/file/expiry checks and add static ancestor-symlink plus controlled parent/ancestor-replacement regressions using synthetic credentials only.
- [x] 10.3 Re-run full offline verification, extend existing scenario mappings with the new regressions and update the verification report to record resolution of both warnings without new model or Docker runs.

**Section 10 result:** both warnings resolved; 366 tests across 54 targets plus two doctests passed, with no ignored tests or warnings. PATH regression failed before the fix; controlled descriptor-race regression and original synthetic probes confirm the fixes. No actual credentials, model calls or Docker runs were used. The deployment remains uncertified and the prior three-prompt allowance remains exhausted.

## Workflow follow-up

- Present the completed implementation for verification and review; apply authorization does not automatically authorize archive, commit or push.
- Sync accepted delta specs and archive only when separately requested; then re-run archive-safe scenario/documentation checks.
- Propose the next reviewed harness batch from `research.md`; do not silently add its adapter implementations to this change.
