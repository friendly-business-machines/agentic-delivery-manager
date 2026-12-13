# Verification Report: add-issue-tracker-integrations

## Scope and summary

Reviewed the active, repo-local `spec-driven` change in
`.worktrees/issue-tracker-integration`, branch `feat/issue-tracker-integration`,
based on `495872cc3f660f547dd78fc70fd9f0c373793154`. Read the proposal, design,
tasks, and all five delta specifications returned by OpenSpec. Reviewed source,
scenario mappings, provider fixtures and executable tests; independently reran the
automated gates. This is an advisory implementation review, not an archive action.

| Dimension | Result |
| --- | --- |
| Completeness | OpenSpec reports 58/58 tasks checked: 54 original tasks plus 4 user-authorized correction tasks. All 35 requirements (32 ADDED, 3 MODIFIED) have identifiable implementation; no unavailable tracking files or wholly absent requirement. |
| Correctness | All 35 requirements mapped below. All 65 scenario names resolve to executable tests, with Beads-specific infrastructure-failure evidence. C1, W1, and W2 are resolved by checked-in regressions. |
| Coherence | Direct dispatch, explicit composition, frozen versions/settings, durable stages, bounded transports, and legacy preservation follow the design. Corrected text preflight now enforces the agreed operation/fidelity boundaries without relaxing requirements. No separate significant pattern finding. |

**Post-correction assessment: 0 open CRITICAL, 0 open WARNING, 0 SUGGESTION
findings from this review.** The initial review found 1 critical issue and 2
warnings; the user explicitly authorized their correction. Changes were tracked
in tasks 13.1–13.4 and did not relax the requirements. All three findings are
retained below as historical evidence, followed by their verified resolutions.
Original implementation line references in those historical descriptions refer to
the pre-correction tree, not the current line layout.

All corrections remain in the isolated worktree. Unrelated primary-checkout
roadmap and execution-adapters files were not write targets or implementation
inputs; their correction-session baseline hashes remained unchanged. Nothing
has been archived or committed.

No applicable artifact-based check was skipped. Installed-tool/live-account smoke
checks are explicitly optional and were **not run**; they are not counted as
passing or made into a new archive prerequisite. The review does not establish
live compatibility, real OS process containment, remote fencing, or exactly-once
effects.

## Initial findings and verified resolutions

### C1 — RESOLVED (initially CRITICAL): GitLab description quick actions

**Resolution:** A shared `validate_literal_text` preflight in
`src/issues/gitlab/mod.rs` now guards supplied create/update descriptions and
notes before HTTP. It rejects status-changing, field-changing, CR-obfuscated,
fenced and substitution command lines without altering safe Markdown. Create and
update regression tests assert invalid input and zero HTTP calls, including
updates combining unsafe descriptions with other fields. A positive regression
confirms unchanged literal text and one mutation per successful operation. Native
default-template behavior is documented separately in `docs/issue-gitlab.md`.

**Initial implementation:** `src/issues/gitlab/mutations.rs:115–116` forwards create
descriptions and `src/issues/gitlab/mutations.rs:170–176` forwards update
descriptions without the quick-action preflight implemented for comments in
`src/issues/gitlab/comments.rs:97–110`.

The pinned GitLab source does not treat these descriptions as inert text:

- [REST issue handlers at the pinned commit](https://gitlab.com/gitlab-org/gitlab/-/blob/c72a4cd9f844e0a2805d57ac53faa8fca24cc3ab/lib/api/issues.rb#L410) invoke `Issues::CreateService`; the update handler invokes `Issues::UpdateService` at line 485.
- [IssuableBaseService](https://gitlab.com/gitlab-org/gitlab/-/blob/c72a4cd9f844e0a2805d57ac53faa8fca24cc3ab/app/services/issuable_base_service.rb#L186-211) interprets description quick actions and merges their changes into operation parameters. Both create (line 222) and update (line 322) invoke it.
- [InterpretService](https://gitlab.com/gitlab-org/gitlab/-/blob/c72a4cd9f844e0a2805d57ac53faa8fca24cc3ab/app/services/quick_actions/interpret_service.rb#L41-80) extracts and executes new commands; the original-text comparison does not suppress newly submitted commands.

Thus a description such as `User-supplied Markdown\n/close` can close an issue,
and other native commands can change fields outside the declared patch. Returning
uncertain after detecting a modified description/status does not prevent those
extra effects. This is not merely unrelated remote automation: it is a known
interpretation of text that this adapter directly supplies.

**Reproduction:** An out-of-tree Rust probe imported the existing fake provider
fixtures, supplied that description to both create and update, and modeled the
native stripped description/closed response. Each adapter call sent one POST/PUT
containing the command; only afterward did it return uncertainty. No real tracker
was contacted. Source research used the same immutable GitLab commit as the adapter.

**Requirements affected:** `issue-tracker-operations/spec.md:34` (native field and
omission semantics), `:122` (no automatic lifecycle/ownership policy), and design
sections 3–4 (bounded declared inputs and explicit operation semantics).

**Recommendation:** Before any mutation, reject supplied create/update
descriptions that the pinned contract can interpret as quick actions, without
silently escaping or rewriting them. Reuse the conservative note preflight where
appropriate. Add create and update regressions proving zero mutation calls for
such input, including a status-changing command and a field-changing command.
Document native default-template behavior separately rather than treating it as
an inert-description guarantee.

### W1 — RESOLVED (initially WARNING): Backlog.md comment normalization

**Resolution:** The adapter rejects a comment if native CRLF/edge-whitespace
normalization would change it, before task reads or writes. The native version
preflight remains. Post-write verification compares the exact requested body,
not a lossy normalized substitute. Regressions cover leading indentation, edge
whitespace/Unicode, and CRLF rejection, plus faithful interior indentation,
paragraphs and Markdown hard breaks. The provider guide now documents rejection,
not acceptance of lossy normalization.

**Initial implementation:** `src/issues/backlog/comments.rs:99–100` normalizes and trims
the body, and `:135` accepts the normalized body as successful. The raw body is
still sent to the native tool, but the adapter knowingly accepts a different
stored Markdown body. `docs/issue-backlog-md.md:116–122` documents this native
normalization; that documentation does not resolve the stricter agreed requirement.

**Reproduction:** The isolated fake-process probe requested
`"    # Code, not a heading"`, provided the native trimmed result
`"# Code, not a heading"`, and received `succeeded`. Removing those spaces changes
an indented code block into a heading. This is more than an incidental transport
line-ending difference.

**Requirement affected:** `issue-tracker-operations/spec.md:56–57` requires
appending the requested body and rejecting content that cannot be faithfully
represented **before mutation**.

**Recommendation:** Preflight bodies whose native normalization changes the
requested content and return an invalid-input/unsupported result before the write;
add an indented-Markdown regression. Alternatively, obtain an explicit approved
requirement/design revision for lossy native-normalized comments. Do not regard the
provider guide alone as approval to narrow the requirement.

### W2 — RESOLVED (initially WARNING): Beads infrastructure-failure mapping

**Resolution:** The scenario now maps to
`tests/issue_beads_reads.rs::beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback`.
That test exercises both a missing executable and an unavailable prestarted
server through the actual Beads adapter. It asserts typed actionable failures,
no empty success, exact read-only argv, the selected executable, closed stdin,
no inherited environment/fallback/admin commands, and unchanged config/store
files. The inventory check also rejects mapping this Beads-specific scenario to
another provider. Existing shared process and Backlog.md tests remain useful
supplementary evidence.

**Initial evidence:** `docs/issue-scenario-coverage.md:61` maps “Local tool or server is
missing” to `tests/issue_backlog_reads.rs:6`. The actual scenario explicitly names
a **Beads** connection at
`openspec/changes/add-issue-tracker-integrations/specs/issue-tracker-operations/spec.md:118–120`.

The referenced test constructs a Backlog.md fixture, so it cannot verify the Beads
adapter's negative path. Shared process missing-executable/version tests exist
(`tests/issue_process.rs:154–178`), and Beads has safe topology/read-only tests.
This finding does **not** mean the Beads adapter or its failure handling is absent.
It means the inventory overstates this particular scenario's direct evidence.

**Recommendation:** Add a Beads-adapter missing-tool and/or unavailable
prestarted-server regression asserting an actionable failure, no empty success,
and no init/install/server-start/fallback calls. Map the scenario to that test.
Retain the useful shared process tests as supplementary evidence.

## Requirement implementation mapping

Paths below are repository-relative. Scenario-level executable references are in
`docs/issue-scenario-coverage.md`; its inventory and unique-archive resolution tests
passed. REMOVED and RENAMED requirements: none.

| Capability / requirement | Implementation evidence | Assessment |
| --- | --- | --- |
| delivery-execution / Direct issue-operation dispatch | `src/runner/coordinator/issue.rs:193–249`; `src/runner/issue_execution.rs:246–331` | Present; direct typed dispatch, no command/harness translation. |
| Explicit branch-local issue bindings | `src/runner/coordinator/issue.rs:19–83`; `src/runner/issue_bindings.rs`; `src/runner/issue_records.rs:79–124` | Explicit captured references, missing-binding wait, parallel isolation tested. |
| Resolve issue requests before dispatch | `src/runner/issue_preparation.rs`; `src/runner/issue_files.rs`; `src/run_store/issue_journal.rs` | Bounded contained preparation and immutable recovery tested. |
| Confirmed issue results precede advancement | `src/runner/coordinator/issue.rs:267–405`; `src/run_store/issue_result_store.rs` | Durable result, artifact acknowledgement, then completion/route. |
| Honest issue interruption and cancellation | `src/issues/classification.rs`; `src/runner/issue_execution.rs:411–433`; `src/run_store/issue_reconciliation.rs` | Unknown effects do not route or authorize replay; cancellation/runtime tests pass. |
| Bounded adapter-driven execution (MODIFIED) | `src/runner/coordinator.rs:751–762`; `src/issues/integrations.rs`; `tests/issue_scheduling.rs` | Shared finite slots, explicit integrations and fake isolation tested. |
| factory-configuration / Named declarative tracker connections | `src/issues/config.rs`; `src/sources.rs:290–326`; `src/validation.rs` | Strict six-provider settings and named-node references. |
| Frozen nonsecret tracker settings | `src/loader.rs`; `src/factory_wire.rs`; `src/runner/issue_records.rs:127–258` | Fingerprints/settings frozen; rotation does not redirect a run. |
| Issue declarations validate offline | `src/declaration_api.py`; `src/issues/declaration.rs`; `tests/issue_cli.rs` | No native/client/credential/request-file execution during loading. |
| Versioned factory compatibility | `src/factory_wire.rs:5–100`; `tests/issue_legacy_fixtures.rs`; `tests/issue_wire_versions.rs` | Genuine legacy canonical bytes/fingerprints preserved. |
| Versioned mixed-format factory (MODIFIED) | `src/sources.rs:290–326`; `src/loader.rs`; `tests/issue_configuration.rs` | Versions 1/2 explicit; invalid versions fail before evaluation. |
| issue-tracker-operations / Six usable tracker integrations | `src/issues/{backlog,beads,github,linear,gitlab,gitea}/mod.rs`; `tests/issue_provider_contracts.rs` | All six run the same basic native lifecycle, individually and together. |
| Explicit operation vocabulary | `src/issues/contracts.rs:127–183`; `src/issues/declaration.rs:53–195`; provider dispatch matches | All 12 operations represented; optional limitations explicit. |
| Native identities and scoped references | `src/issues/contracts.rs:39–124`; `src/runner/issue_records.rs:105–124`; provider record/get validation | Native API/display/local IDs and frozen scopes distinguished. |
| Native status and field semantics | `src/issues/contracts.rs:210–324`; provider mutation modules | Implemented; C1 resolved with shared description/notes preflight before HTTP. |
| Bounded queries and honest pagination | `src/issues/contracts.rs:326–378,633–663`; `src/issues/rest.rs`; provider list/page helpers | Explicit page completeness/cursors; unsupported filters reject. |
| Explicit comment operations | Provider `comments.rs` modules | Native append/list implemented; W1 resolved by rejecting lossy input and verifying exact accepted bodies. |
| Explicit relationship semantics | Provider relation modules; `src/issues/beads/comments.rs`; `src/issues/backlog/comments.rs:138–177` | Native direction/types preserved; unsafe incremental replacement rejects. |
| Capability evidence and metadata | Six provider capability/metadata builders; `src/issues/contracts.rs:551–631` | Implemented support is distinct from unknown/scoped availability. |
| Runtime credential isolation | `src/issues/credentials.rs`; `src/runner/issue_preparation.rs:75–93,229–282`; `src/runner/issue_execution.rs:270–323` | Explicit resolver, pre-persistence checks, actual-call resanitization. |
| Bounded and destination-scoped transports | `src/issues/http/{scope,live,mod}.rs`; `src/issues/process/{mod,files}.rs`; `src/issues/{budget,integrations}.rs` | TLS/origin, argv/environment, deadlines, bytes and budgets tested. |
| No hidden tracker administration | `src/issues/{backlog,beads}/config.rs`; native ports/preflight; `tests/issue_process.rs` | Safe configuration/containment refusal implemented; W2 resolved with actual Beads-adapter failure coverage and mapping. |
| No automatic lifecycle or ownership policy | Explicit issue dispatch, no lifecycle hooks; terminal/read-only acceptance tests | Explicit operation policy preserved; C1's supplied-description quick-action path now rejects before HTTP. |
| User-managed agent tracker access | `src/runner/issue_execution.rs:145–195,343–354`; `src/runner/ports.rs:14–29`; acceptance/CLI tests | No MCP/tool/credential injection or claim that agent-side work has issue receipts. |
| Provider contract verification | Six pinned fixture directories; `tests/support/issue_conformance.rs`; `tests/issue_provider_contracts.rs` | Default fake suite needs no installed tracker tools or live credentials. |
| local-run-state / Versioned issue-capable run state | `src/runner/records.rs:103–203`; `src/run_store/mod.rs`; legacy tests | Explicit wire/store versions, no automatic migration. |
| Durable resolved issue intent | `src/runner/issue_records.rs`; `src/run_store/issue_journal.rs` | Prepared versus MayHaveStarted and one-use release permits tested. |
| Durable issue results and artifact recovery | `src/runner/issue_results.rs`; `src/run_store/issue_result_store.rs`; `src/runner/issue_files/publication.rs` | Immutable result and local-only projection/completion recovery. |
| Evidence-based issue reconciliation | `src/runner/issue_reconciliation.rs`; `src/run_store/issue_reconciliation.rs:36–92` | Epoch/revision/attribution and explicit trust/provenance guards. |
| Inspectable issue-operation history | `src/run_store/issue_reconciliation.rs:94`; issue ledger/result records | Offline DB-only inspection, no tracker/credential access. |
| workflow-definition / First-class inert issue-operation declarations | `src/declaration_api.py:17–22`; `src/model.rs:76`; `src/issues/declaration.rs` | Owned inert data; version-1 issue extensions reject. |
| Explicit issue input sources | `src/issues/declaration.rs:71–195,198–283`; `src/runner/issue_preparation.rs` | Closed selectors/files, no generic output-expression evaluation. |
| Structured issue-operation outcomes | `src/issues/contracts.rs:156–206`; `src/validation.rs`; issue result/runner validation | All fixed outcomes explicit; uncertain operations remain non-routable. |
| Explicit issue result artifacts | `src/runner/issue_results.rs:102–127`; `src/runner/issue_files/publication.rs`; coordinator publication barrier | Visit attribution, safe substitutions, reservations and no-overwrite checks. |
| Explicit completion and durable handoff conventions (MODIFIED) | Terminal validation/reducer; `tests/issue_definitions.rs`; `tests/issue_acceptance.rs` | Factory endpoint is preserved; no mandatory merge/closure/recovery entrypoint. |

## Design adherence and boundaries reviewed

- Issue nodes remain data-only Python declarations. Explicit Rust composition
  supplies integrations and an optional existing agent/command delegate. No new
  `adm run` or `adm issue` frontend or default live registry was found.
- Version-1 and version-2 factory/header/store dispatch is explicit. Genuine
  pre-change fixture bytes, fingerprints and restart history pass current tests.
- Request preparation, durable send release, attributable results, exact artifact
  publication, and final completion remain distinct. Fault/restart matrices and
  local publication retry tests pass without replaying mutations.
- Bindings stay explicit and branch-local. Queries do not establish task identity,
  claims, ownership or synchronization. Native status and relationship distinctions
  are kept rather than approximated across providers.
- HTTP/native boundaries use finite budgets and explicit scoping; native process
  containment remains an embedding trust boundary. Optional feature and provider
  limitations are documented without presenting fake results as live acceptance.
- File/module layout follows existing Rust boundaries; strict formatting and
  Clippy pass. The review found no separate significant pattern inconsistency.
- Corrected text preflight rejects known unsafe/lossy input before mutations.
  Recovery still preserves uncertainty after effects; it does not authorize extra
  commands or make a lossy body faithful. Server templates/automation and native
  process containment remain explicit trust boundaries, not new safety guarantees.

## Executed checks

Passed again after the authorized corrections (original review: 420 tests):

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test` — **425 passed including doctests**
- `cargo test --all-targets`
- `cargo run --example issue-runner`
- Both offline example validators; fingerprints unchanged:
  - version 1: `f07b2230a491c84e47cec233b64dfe8e43ca18711d41cb2c504fa5592f54b9d8`
  - version 2: `727e8c3a01ec9b9164f67b01b3224b3ee36c89018bb3a983aa40b9f78e5f6927`
- Strict active-change validation and strict validation of all four current main specs
- `git diff --check`

Initial temporary adversarial probes (historical, before corrections; superseded
by checked-in regression tests):

- Source: `/tmp/adm-issue-verification-probes/src/main.rs`
- Command: `cd /tmp/adm-issue-verification-probes && cargo run --offline`
- Observations: both GitLab mutations forwarded a slash-command description before
  becoming uncertain; Backlog.md returned success for a comment trimmed from an
  indented code block into a heading.
- These imported the existing fake transport fixtures. They are not installed-tool
  or live-provider compatibility tests. Public immutable GitLab source was fetched
  for protocol review only.

Initial review logs: `/tmp/adm-issue-verify-tests.log`,
`/tmp/adm-issue-verify-all-targets.log`, `/tmp/adm-issue-verify-probes.log`.
Correction logs: `/tmp/adm-issue-fix-tests.log`,
`/tmp/adm-issue-fix-all-targets.log`, plus red-phase logs
`/tmp/adm-issue-fix-gitlab-red.log` and `/tmp/adm-issue-fix-backlog-red.log`.

The GitLab and Backlog.md rejection regressions failed before the respective
fixes and passed afterward. Checked-in correction evidence:

- `tests/issue_gitlab_writes.rs::gitlab_create_description_quick_actions_reject_before_http_without_partial_field_writes`
- `tests/issue_gitlab_writes.rs::gitlab_update_description_quick_actions_reject_before_http_without_partial_field_writes`
- `tests/issue_gitlab_writes.rs::gitlab_safe_literal_descriptions_are_not_escaped_or_rewritten_for_create_or_update`
- `tests/issue_backlog_comments.rs::backlog_comments_changed_by_native_normalization_reject_before_task_reads_or_mutation`
- `tests/issue_backlog_comments.rs::backlog_faithful_comment_markdown_retains_interior_indentation_newlines_and_hard_breaks`
- `tests/issue_beads_reads.rs::beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback`

## Final assessment

**All applicable checks passed after correction. C1, W1, and W2 are resolved;
no critical issues or warnings remain from this review.** No requirement was
relaxed, and no live smoke check is claimed. Ready for archive subject to the
project's separate user-authorization requirements; no archive or commit was
performed.
