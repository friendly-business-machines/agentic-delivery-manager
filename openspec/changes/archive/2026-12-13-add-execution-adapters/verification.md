# Verification: add-execution-adapters

Supporting review report; not a new tracked schema artifact or archive authorization.
Verification is source/test self-review, not an independent deployment certification.

## Archive disposition

Archived with explicit operator confirmation to
`openspec/changes/archive/2026-12-13-add-execution-adapters/` using `spec-driven`.
All artifacts and **46/46 tasks** were complete. All four delta specs were already
synced and compared exactly before the move; archival did not change the six main
specs. The original `.openspec.yaml` is preserved and the active change is gone.
Public roadmap/status links now point to this archive.

Post-archive gates passed: **366 tests / 54 targets plus two doctests**, zero ignored
or warnings; fmt, all-target offline check, Clippy `-D warnings`, strict validation
of all six main specs, example-factory validation and whitespace checks. Archive-safe
coverage still resolves this unique archive, including the independent runner map.
Transcript: `/tmp/adm-adapters-post-archive-tests.txt`. No model/Docker calls,
commit or push were performed. Deployment remains uncertified; remote cancellation
and the previously disclosed live-smoke limits are unchanged. The reports below
retain their original pre-archive context.

## Current verification after authorized warning fixes

Both reproduced warnings below are **resolved**. The user explicitly requested
these fixes; section 10 tracks their implementation and re-verification. No new
model/Docker calls, login reads, refresh attempts, main-spec sync, archive, commit
or push occurred. Credential tests/probes used synthetic files only.

| Dimension | Result |
| --- | --- |
| Completeness | 46/46 tasks resolved; all 22 added/modified requirements mapped |
| Correctness | All 65 scenarios retain executable mappings; both reproduced boundary discrepancies fixed and regressed |
| Coherence | Existing cwd/authority/source-read contracts preserved; no API/schema compatibility shim, scheduler or live authority expansion |

**Warning 1 resolution:** `command::resolve_executable` now resolves relative and
empty explicit PATH entries against the bound cwd, preserving original search
order. It never skips an earlier relative candidate to reach a later approved one.
`command_driver::explicit_relative_and_empty_path_entries_preserve_cwd_resolution_and_shadowing`
checks `.`, a relative subdirectory, empty entries, relative-only PATH and precedence
against absolute entries. The test failed on the old implementation. The original
read-only probe now reports the expected different-approved-executable rejection.

**Warning 2 resolution:** `pi::oauth` traverses ancestors with descriptor-relative
`openat` plus directory/no-follow/close-on-exec flags, then opens the final source
relative to its retained parent. Final-file no-follow/nonblocking and bounded,
owned, private, single-link, OAuth/provider/expiry checks remain intact. A static
public-provider regression rejects symlinks in direct and earlier ancestors and
`..` paths, without changing source bytes. The module unit test
`retained_source_parent_cannot_be_redirected_by_parent_or_ancestor_replacement`
controls the precise parent-resolved/file-not-opened window for both replacement
locations; only the original approved lease is read and a fresh symlinked traversal
is refused. The original synthetic concurrent probe also accepted **zero redirected
leases in 10,000 attempts**; this timing-based observation supplements, not replaces,
the deterministic regression.

Fresh full verification passed: **366 tests / 54 targets, two doctests, zero ignored
or warnings**; fmt, all-target offline check, Clippy `-D warnings`, strict active/main
OpenSpec validation, example-factory validation, shell syntax and diff whitespace.
Transcript: `/tmp/adm-warning-fixes-tests.txt`. The 22-requirement/65-scenario map,
archived runner coverage, six-boundary trace and 27-case fault matrix remain intact.
No applicable task/spec/design/pattern check was skipped. No outstanding critical,
warning or suggestion issues remain from this review. **All checks passed. Ready
for archive**, subject to separate user authorization; this is not deployment
certification. Provider-side cancellation and the previously disclosed live-smoke
limits are unchanged. Historical findings and evidence follow for provenance.

## Prior OpenSpec verification (before warning fixes)

Schema: `spec-driven`, repository-local planning root. All proposal, delta-spec,
design and task artifacts were read. Apply reports `all_done`; that is checklist
context, not a correctness verdict. This review did not implement fixes, sync main
specs, archive, commit, push, contact a model, or launch Docker.

| Dimension | Result |
| --- | --- |
| Completeness | 43/43 checkboxes complete; all 22 added/modified requirements have implementation evidence; no removed/renamed requirements |
| Correctness | 22/22 requirements mapped; all 65 scenarios have executable test references; two implementation divergences below |
| Coherence | Design and code-pattern checks performed; explicit construction, owned services, separate evidence, epoch/generation fencing and single Rust scheduler retained; two boundary discrepancies below |

Fresh gates passed: **363 tests across 54 targets, two doctests, zero ignored**;
format check, all-target offline check, Clippy `-D warnings`, strict active/main
OpenSpec validation, example-factory validation, shell syntax, and diff whitespace.
Full test transcript: `/tmp/adm-verify-adapters-tests.txt`. The coverage validator
also exercises missing/duplicate/foreign mappings and active/archive ambiguity.
No applicable task/spec/design/pattern check was skipped. This is requirement and
scenario verification, not an exhaustive audit of every execution interleaving.

### CRITICAL

None found.

### Prior WARNING 1 — Explicit relative PATH entries silently skipped (resolved)

`src/adapters/command.rs:102-104` removes every non-absolute PATH entry before
searching. With explicit `PATH=.:/approved/bin`, a different executable at the
bound cwd is skipped; the later approved binary is accepted rather than reporting
shadowing or unsupported PATH semantics. This diverges from the design's declared
program resolution against the explicit cwd/PATH and its prohibition on silently
selecting a different file.

A read-only synthetic probe reproduced `Ok(())` with different harmless `probe`
files in cwd and the later approved directory. No program under test was launched.
Probe source: `/tmp/adm-verify-path-probe.rs`. Existing coverage at
`tests/command_driver.rs:399` tests absolute PATH shadowing only.

**Recommendation:** resolve relative and empty entries against the explicitly bound
cwd in their original order, or reject them before searching. Do not silently skip
them. Add regressions for `.`, another relative directory, and empty PATH entries.

### Prior WARNING 2 — Subscription-source parent symlink race (resolved)

`src/adapters/pi/oauth.rs:120-129` canonicalizes the parent, then separately opens
the complete pathname. `O_NOFOLLOW` protects only the final component. Replacing
an ancestor with a symlink between these calls can therefore select a different
private, owned, regular credential file while passing the current checks. This
diverges from the follow-up's approved-source/no-follow isolation intent.

A synthetic-only test reproduced acceptance of the other directory's access lease
on attempt 46 while swapping the parent directory for a symlink. No real login,
credential, model or network was used. Probe source:
`/tmp/adm-verify-oauth-parent-probe.rs`. `tests/pi_oauth.rs:69` covers a final-file
symlink, but not this ancestor replacement.

**Recommendation:** open/traverse and retain parent directory descriptors with
no-follow checks, then open the source descriptor-relatively, as the resource
backend already does. Add a controlled ancestor-replacement regression verifying
that redirected source credentials are never returned.

### SUGGESTION

None additional.

### Implementation evidence index

- Live selection/preflight: `src/adapters/profiles.rs:119`,
  `src/adapters/preflight.rs:87`.
- Immutable attribution and epoch/generation authority:
  `src/adapters/contracts.rs:263`, `src/adapters/lifecycle.rs:588` and `:641`;
  `tests/adapter_control_affinity.rs`.
- Structured results and joint settlement: `src/adapters/pi/result.rs:72`,
  `src/adapters/receipts.rs`, `src/adapters/lifecycle.rs`.
- Operator authority and isolated credentials/environment:
  `src/adapters/authority.rs`, `src/adapters/environment.rs`,
  `src/adapters/pi/oauth.rs` (warning above).
- Finite owned transport/service: `src/adapters/transport.rs`,
  `src/adapters/service.rs`; transport pressure/control tests.
- Commands/termination: `src/adapters/command.rs:84` (warning above),
  `src/decisions.rs:45`, `tests/command_driver.rs`, `tests/command_termination.rs`.
- Human questions: `src/adapters/human.rs:86` and `:127`.
- Versioned Pi RPC, frozen input, exact skills and continuation:
  `src/adapters/pi/{profile,prompt,turn,inventory,control,continuation}.rs`,
  `src/adapters/skills/unix.rs`, `src/adapters/pi/sessions.rs`.
- Independent durable evidence/bindings: `src/adapters/journal.rs:329`,
  `src/adapters/ledger.rs:585`; the 27-case cross-store fault matrix and
  six-boundary integrated trace passed.
- Format compatibility: `src/run_store/mod.rs:734`,
  `tests/store_migration.rs`, genuine v1 fixture and older-reader gate.
- Bounded injected execution and inert validation/fakes: `src/runner/`,
  `tests/adapter_pressure.rs`, `tests/adapter_inert.rs` and archived runner tests.

### Limits and final assessment

The existing three-admission smoke reports were read, not rerun. They record two
completions (the second with clean teardown) and one cancellation attempt with
local stopping but unproven provider-side cancellation. The first report predates
the corrected cleanup fields and has no wrapper `cleanup.json`; it is not used to
infer stronger stop proof. Deployment remains uncertified. Live skill selection,
reuse/continuation/replacement and remote cancellation are not established by these
runs. These are disclosed deployment limits, not newly invented archive gates;
tasks 8.6 and 9.4 explicitly allow uncertified/inconclusive dispositions.

**No critical issues. Two warnings to consider. Ready for archive (with noted
improvements).** Recommend resolving both reproduced boundary discrepancies before
further live use. This advisory assessment neither certifies deployment nor
authorizes archival/publication; implementation fixes require the apply workflow.

## Subscription follow-up snapshot (before warning fixes)

At that snapshot, all **43/43** tracked tasks were resolved. Current offline gates pass **363 tests /
54 targets plus two doctests**, with zero ignored or warnings; fmt, all-target check,
Clippy `-D warnings`, strict active/main specs, example factory and diff checks pass.
All **65** delta scenarios map to executable tests, including the added OAuth lease
and required-low-policy cases. Main specs remain unchanged; nothing was archived,
committed or pushed.

The separately authorized real experiment used **three original prompt admissions**
with `openai-codex/gpt-6-luna`, verified low thinking and a 512-token output policy.
Two runs returned valid attributed envelopes with once-only committed receipts. The
second also sealed retained history and had clean runner/service/driver teardown.
The third attempted cancellation: local processes stopped, but provider-side
cancellation remained unproven, correctly blocking a successful-pause claim. Actual
subscription access/completion was observed; deployment is still **uncertified**.
No further calls are authorized by the exhausted three-call allowance.

Read-only access leases never copied refresh grants or opened the existing login
for write. Generated auth and temporary lease exports were scrubbed/removed. The
Rust embedding and Pi ran in a pinned existing Docker image without pulls,
privileged mode, repository/socket/host-bind mounts; owned containers and disposable
evidence volumes were removed. Copied evidence is sensitive and not a portable
recovery store. Exact nonsecret results and private local paths are recorded in
`docs/pi-profile-smoke.md`.

Live preparation exposed Pi's inert `models-store.json` creation even offline.
Only exact empty, private, no-follow, single-link stores are recognized; populated
catalogs/endpoints remain forbidden. A separate regression ensures refusal to reuse
history cannot leave a stale Running cache after durable business completion.
Final source adds stricter malformed-policy/proc-inventory handling; no additional
live calls were made after the three-prompt budget. All further changes were checked
offline. Live skill selection, reuse/continuation/replacement and remote cancellation
are **not verified** by these three runs. No full deployment certification or archive
readiness is inferred from the partial experiment.

## Original 39-task baseline (historical)

The following scorecard records the pre-subscription delivery. Its 62-scenario,
354-test and unperformed-smoke statements are historical, superseded above.

## Summary

| Dimension | Result |
| --- | --- |
| Completeness | 39/39 tracked tasks; 8.6 uses its explicit uncertified alternative, not a performed smoke |
| Correctness | 22 delta requirements implemented; all 62 scenarios mapped to executable tests; Linux credential-free suite passes |
| Coherence | Explicit preparation, immutable attribution, owned bounded service, joint scope proof and durable compatibility retained |
| Not verified | Actual deployment Pi/model smoke: no credential/network/spend opt-in or conformant deployment scope supplied |

**No critical issues found in the authorized checks.** Actual deployment smoke is
not verified and the deployment is **uncertified**. This report does not claim full
live-deployment verification or authorize main-spec sync, archive, commit or push.

## Executed gates

- `cargo fmt --check` — passed.
- `cargo test --offline --all-targets --quiet` — **354 tests / 51 targets**, zero
  failures, zero ignored, no warnings. Targets include inert compiling examples.
- `cargo test --offline --doc --quiet` — **two doctests**, passed.
- `cargo check --offline --all-targets` — passed.
- `cargo clippy --offline --all-targets -- -D warnings` — passed.
- `openspec validate add-execution-adapters --strict --no-interactive` — passed.
- `openspec validate --specs --strict --no-interactive` — all four main specs passed;
  main specifications were not synced or modified.
- Offline example factory validation — passed, fingerprint
  `feb318739607adde5c151cdc9fc34156e90c6a64a2b9907ba2004476f49eb898`.
- `git diff --check` — passed.

The full test transcript is also retained locally at `/tmp/adm-adapters-tests.txt`;
that temporary path is supplementary, not required for the executable coverage map.
No installed harness, model service, credentials or network were used by these gates.
No commits, pushes or archive operation were performed.

## Requirement implementation mapping

The repository-relative `docs/adapter-scenario-coverage.md` maps every scenario to
concrete tests; `tests/adapter_coverage.rs` verifies exact counts, uniqueness,
executable references, negative mapping cases and unique active/archive resolution.

| Delta requirement | Principal implementation |
| --- | --- |
| Explicit live adapter selection | `src/adapters/profiles.rs`, `preflight.rs` |
| Whole workflow execution preflight | `preflight.rs`, `preparation.rs`, `host.rs` |
| Immutable attributed requests | `contracts.rs`, `service.rs`, `lifecycle.rs`, `src/runner/ports.rs` |
| Attributable declared agent completion | `pi/events.rs`, `pi/result.rs`, `pi/control.rs`, `receipts.rs` |
| Independent execution authority | `authority.rs`, `environment.rs`, `pi/profile.rs` |
| Bounded responsive transport | `transport.rs`, `service.rs`, `recovery.rs`, `command.rs` |
| Evidence based native reconciliation | `ledger.rs`, `lifecycle.rs`, `pi/driver.rs`, `command.rs` |
| Operation wide stopping | `lifecycle.rs`, `pi/control.rs`, `pi/driver.rs`, `command.rs` |
| Literal real command execution | `command.rs`, `scope.rs` |
| Mechanical command termination | `command.rs`, `src/runner/records.rs`, `src/decisions.rs` |
| Durable human question gateway | `human.rs`, existing runner durable controls |
| Verified support profiles | `profiles.rs`, `pi/profile.rs`, fixture provenance, explicit uncertified smoke record |
| Version checked native Pi RPC | `pi/profile.rs`, `transport.rs` |
| Frozen contextual Pi instructions | `pi/prompt.rs`, `pi/turn.rs` |
| Isolated captured Pi skills | `skills.rs`, `skills/unix.rs`, `pi/inventory.rs` |
| Explicit Pi launch authority | `environment.rs`, `authority.rs`, `pi/profile.rs`, `pi/sessions/files.rs` |
| Stable native Pi session binding | `pi/sessions.rs`, `pi/sessions/files.rs`, `ledger.rs` |
| Pi quiescence and controlled continuation | `pi/continuation.rs`, `pi/control.rs`, `pi/driver.rs`, `lifecycle.rs` |
| Bounded adapter-driven execution (modified) | existing runner/coordinator plus explicit `preflight.rs`/`service.rs` composition |
| Durable adapter operation evidence | `journal.rs`, `ledger.rs`, `receipts.rs` |
| Durable native bindings | `contracts.rs`, `ledger.rs`, `pi/sessions.rs` |
| Adapter related format compatibility | `src/run_store/mod.rs`, independently versioned `journal.rs`/`ledger.rs` |

Adapter paths in the table are relative to `src/adapters/` unless prefixed with
`src/`. Main-spec factory/workflow semantics, Python declaration scheduling boundary
and intentionally uncapped interpreter memory are unchanged.

## Integrated and adversarial evidence

- `adapter_integration` compares a frozen two-task/parallel/Pi/command/human/limit
  workflow with uninterrupted execution at intent, acceptance, retained receipt,
  join, pause and runtime-handler replacement boundaries. It checks logical IDs,
  actual original prompt digests/native-session maps, joins/counters, spent measured
  runtime and one original effect admission per operation. Native generation/launch
  bindings are checked within each run. Crash-tail uncertainty is separately
  asserted, not silently normalized into an uninterrupted guarantee.
- `adapter_fault_matrix` exercises **27** native completion × runner completion ×
  journal acknowledgement before/during/lost-ack combinations, with one committed
  transition and retained receipts, never new business admission. Admission,
  acceptance, input registration, session readiness/checkpoint, continuation and
  quiescence faults have separate focused suites.
- Writer epochs verified by the journal fence stale native controls before callbacks
  even before a retained driver's cache is rebound. Owned input facts may cross actor
  replacement only for the exact admitted scope/reference/frame digest, never grant
  fresh input permission or mutate a continuation. Idle replies may overtake event
  attribution, but only already-committed exact pump facts enter terminal validation.
- Pressure tests exercise a mixed fork with two actual children, 16 sequential visits
  sharing one logical session with no retained idle pipes, single-slot native and
  command runtime handlers, saturated output/control channels, bounded journal
  records, and host closure after old controller permissions are fenced. Native
  process slots are separate from retained scope metadata; unresolved evidence is
  not evicted and repeated pipe cleanup cannot erase uncertainty.
- The archived runner's **47 execution tests**, independent **55-scenario** map and
  six-boundary fake trace pass, including stalled-inspection preemption and repeated
  effective automatic-cap-pause recovery. Their assertions were not weakened to
  obtain live-adapter acceptance.
- Genuine v1 fixture bytes, explicit atomic v1→v2 migration/fault checks and older
  reader rejection preserve durable semantics. Ordinary adapter records remain v1;
  separately journaled continuation chains use explicit operation-record v2.

## Intentional limits and remaining authority boundary

Only Pi's source/version-matched `pi-rpc-1.6.1-v1` profile and initial Linux literal
commands are implemented; the other nine requested harness families remain pending.
There is no permissive production scope provider, portable sandbox claim, `adm run`,
production frontend, full human UI, Beads/Git integration or detached daemon.
Unix secure filesystem identity requirements remain fail-closed on unsupported
hosts/filesystems. Native fixtures are controlled no-fork/no-tools children, not
certification of real tool/descendant/remote-work containment.

`docs/pi-profile-smoke.md` records **not performed / deployment uncertified** and the
bounded opt-in procedure. No missing deployment evidence was relabeled passed.
Further model access, deployment integration, archival or publication needs its own
explicit operator authorization.
