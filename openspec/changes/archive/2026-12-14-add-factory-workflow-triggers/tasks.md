# Tasks

## 1. Starting-trigger definitions and compatibility

- [x] 1.1 Add the proposed trigger-aware format revision and version-specific declaration API/model/wire handling; verify existing v1/v2 source examples and frozen byte/fingerprint fixtures retain their legacy behavior and that unknown versions fail closed.
- [x] 1.2 Add explicit named manual and issue-tracker starting declarations and structural validation; test missing/empty triggers, unknown types, duplicate names, names reused across workflows, a manual-only workflow without trackers, and rejection of undeclared manual invocation.
- [x] 1.3 Add bounded owned AND/OR expressions and condition declarations; test grouped `open AND (ready OR urgent)`, empty/malformed expressions, explicit match-all, unknown connection references, multiple sources in one workflow, and shared connections across workflows.
- [x] 1.4 Add project backlog defaults, workflow overrides and workflow-declared re-entry configuration; test omission/inheritance, precedence, default ignore/default re-entry, invalid values and deterministic frozen snapshots.
- [x] 1.5 Document the format transition and definition syntax alongside manual/issue starting-point examples; validate the examples offline and extend CLI sentinels to prove no polling, credentials, trigger catalog or delivery side effects occur during validation.

## 2. Real read integration and Boolean evaluation

- [x] 2.1 Factor scoped provider read construction below visit-specific execution and expose a read-only detection interface; use fake process/HTTP transports for all six existing integrations to verify actual list request construction, credentials, attribution, sanitized errors and absence of mutation or live fallback.
- [x] 2.2 Implement bounded expression planning/evaluation using qualified-identity set intersection/union or equivalent proven pushdown; verify an issue satisfying both OR alternatives is one match, AND grouping is respected, and unsupported native conditions are reported without approximation.
- [x] 2.3 Add paginated complete-scan evidence, unknown-state handling and bounded failure/backoff isolation; test later-page matches, incomplete pages, missing/repeated/invalid continuations, permission failures and a healthy trigger progressing beside a degraded one.
- [x] 2.4 Document provider condition semantics, discovery completeness requirements and polling limitations; verify adapter fixtures substantiate the documented supported conditions and distinguish incomplete discovery from an empty result.

## 3. Startup backlog and matching observations

- [x] 3.1 Implement a fresh startup observation epoch with effective backlog policy; test default ignore at first startup and restart, including matches arising during downtime, and project/workflow include overrides.
- [x] 3.2 Implement configured observed-state transitions; test older issues becoming eligible, unchanged matches across polls, observed leave/re-entry under default and disabled settings, and removal/re-addition entirely between polls producing no invented transition.
- [x] 3.3 Keep execution history out of eligibility evaluation; test included startup backlog containing a previously executed issue and newly matching issues whose earlier executions are still active, with no completion/ownership classifier or issue-to-run uniqueness constraint.
- [x] 3.4 Add observation limits, incomplete-baseline reporting and resource-pressure behavior; test that incomplete/failed reads cannot invent negatives, startup discovery cannot silently bypass ignore-backlog policy, and saturation cannot consume an activation as though it started. Document initialization/degraded states and setting precedence.

## 4. Durable activations and runner startup

- [x] 4.1 Add the private versioned local trigger catalog with explicit initialize/open, local writer exclusion, observation epochs, immutable activation records and offline inspection; fault-test acceptance/observation transactions, replay of the same occurrence, stable native identity, new activations for the same issue and secret-free diagnostics.
- [x] 4.2 Add attributed run-store staging, no-replace durable publication and verified readiness; fault-test before/after acceptance, partial staging, post-publication/pre-readiness interruption, and corrupt/missing ready state, asserting no dispatch before readiness and no replacement activation during recovery.
- [x] 4.3 Compose accepted activations with the existing runner and versioned frozen starting context; test partial execution recovery, uncertain external effects, preserved administrative holds and a new startup's independent backlog policy without deleting or conflating existing runs.
- [x] 4.4 Implement declared manual invocation with explicit invocation identity; verify retry of the same invocation returns its accepted execution, two deliberate invocations remain distinct, and no special rerun API or terminal-before-new-start rule is introduced. Document activation recovery separately from user-defined work policy.

## 5. Starting input and foreground composition

- [x] 5.1 Expose the qualified starting context to embeddings and explicit workflow reference selection; test source connection/native identity preservation, starting-issue selection from different tracker sources, explicit interactions with another configured tracker, missing required manual input and no automatic proposal/task-role assignment.
- [x] 5.2 Compose the foreground library with explicit real tracker readers, credential/workspace/execution capabilities, finite scheduling and shutdown controls; test fair progress, capacity bounds, late-result fencing, stop/reconciliation evidence and read-only inspection without tracker access.
- [x] 5.3 Document and deliver the foreground library example using disposable fake transports and real provider request paths; execute manual starts, ignored/included backlog, new matches and re-entry across GitHub/Linear sources, with no implicit tracker writes or claim service.

## 6. Integrated acceptance

- [x] 6.1 Add an end-to-end startup/restart fixture that distinguishes recovering one accepted activation from evaluating configured backlog for new activations; verify identical issue inputs do not impose one-execution-per-issue behavior and no prior-run history silently changes criteria.
- [x] 6.2 Add author-policy fixtures using separate workflows and a graph branch for initial/subsequent work; verify only the authored criteria/actions determine that behavior, no built-in first/subsequent classifier or rerun stage is inserted, and arbitrary claiming remains outside the trigger service.
- [x] 6.3 Map every delta scenario to executable verification and run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, example validation/execution and strict OpenSpec validation. Record fake-transport evidence separately from unverified installed-tool/live-account compatibility.
