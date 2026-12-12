# Tasks

Only the definition/validation slice is tracked here. Deferred execution decisions are recorded in `design.md`, not implementation tasks for this change.

## 1. Rust package and Monty compatibility boundary

- [x] 1.1 Create the Rust library and `adm` binary package with build-output ignores; verify `cargo check --all-targets` succeeds without installing CPython, Pi, or Beads.
- [x] 1.2 Pin exact compatible released Monty dependencies and add focused embedding tests for final-expression data, supplied declaration/helper modules, and rejected live/async results; verify these tests exercise the actual pinned APIs rather than upstream-only examples.
- [x] 1.3 Document supported Python features and the declaration-only capability boundary in `docs/workflow-definitions.md`; verify each supported-feature example runs through Monty in tests.

## 2. Project files, instruction resolution, and source capture

- [x] 2.1 Implement the versioned TOML settings and deterministic convention-based discovery of YAML agents, Python workflows, and `workflows/lib/` helpers; verify adding files needs no manifest registration, helper files are not entrypoints, directory overrides work, and duplicate IDs or attempted API shadowing fail.
- [x] 2.2 Parse strict TOML/YAML, resolve inline or Markdown prompts, and capture bounded discovered sources before evaluation; verify versions, wrong types, unknown fields, duplicate document keys, exactly-one-prompt-source rules, missing required sources, absolute references, prompt-relative resolution, external symlinks, and directory cycles.
- [x] 2.3 Discover Agent Skills bundles and validate metadata, unique skill names, and per-agent `skills` references; capture bounded selected bundle resources and verify empty-by-default availability, reviewer-only selection, unknown/duplicate references, resource containment, and no script invocation or automatic permission grants.
- [x] 2.4 Document minimal settings, discovery conventions, prompts, and explicit skill selection in `docs/factory-configuration.md`; verify a mixed-format fixture with reusable agents, helper source, and a selected skill loads without a file registry, installed harnesses, or credentials.

## 3. In-process definition evaluation and declaration API

- [x] 3.1 Implement the direct Monty embedding wrapper and bounded result conversion without an evaluation worker or IPC; verify normal interpreter errors, malformed/oversized declaration results, source provenance, repeated independent loads, and no partial factory accepted on returned failure.
- [x] 3.2 Supply the pure `adm` builders and captured `lib` helper modules discovered by convention, returning lists of inert declarations; verify helper imports without registration, repeated node/route detection, missing graph results, and no retained Monty continuation after conversion.
- [x] 3.3 Enforce the declaration import/capability allowlist and finite interpreter/recursion/source/output budgets; verify denied host-file/environment/network/process access, unavailable imports, endless construction loops, and budget exhaustion without delivery actions.
- [x] 3.4 Document direct embedding defaults, explicitly uncapped interpreter memory, and cooperative-check limits; verify examples match tested behavior, diagnostics stay distinguishable from validation results, no global allocator is installed, and documentation does not promise OOM/crash containment or hard compilation deadlines.

## 4. Rust graph validation and pure workflow decisions

- [x] 4.1 Normalize and validate agent, command, human-input, and terminal declarations with source provenance and task/proposal context annotations; verify missing references, exact outcome coverage, custom human choices, pending input, fresh-session defaults, task-reuse restrictions, and rejection of automatic command-retry settings.
- [x] 4.2 Validate entry/destinations, duplicate IDs/routes, reachability, terminal paths, and cycles without mandatory caps; verify positive proposal task-loop/rework fixtures and negative dangling/unreachable/dead-end cases.
- [x] 4.3 Add fork/join graph controls and recursive branch-containment validation; verify nested sections, loops inside branches, join-before-rework, mismatched joins, sibling crossings, early terminal escapes, and invalid limit-handler escapes.
- [x] 4.4 Add pure named-outcome, command-status, human-decision, and all-branch join helpers over supplied facts; verify unknown outcomes, all three mechanical command results, pending human input, and rejection of stale parallel-round results without scheduling any work.
- [x] 4.5 Validate optional pathway caps, task/proposal scopes, duration settings, and handler references; add pure cap decisions and verify three permitted rework traversals, denied fourth traversal, separate task budgets, proposal-wide budgets, handler selection, and excluded-human-wait defaults without implementing clocks.
- [x] 4.6 Add canonical resolved-factory serialization and content fingerprinting; verify stable fingerprints despite filesystem enumeration order, changed fingerprints for changed definitions/prompts/selected skill resources, and immutability after source edits or additions until an explicit new load.
- [x] 4.7 Document the public builders, graph rules, session policies, limits, and file/Beads handoff convention in `docs/workflow-definitions.md`; verify a scenario-to-test checklist covers both specs and clearly separates definition tests from deferred execution behavior.

## 5. Validation CLI and examples

- [x] 5.1 Implement `adm factory validate [--project <directory>]` with deterministic source-aware errors and exit statuses; verify integration tests for current/explicit project directories, no ancestor discovery, parse/evaluation errors, invalid graphs, and no false success on partial failure.
- [x] 5.2 Add an example factory under `examples/proposal-factory/.adm/` with minimal TOML settings, discovered YAML agents, Markdown under `prompts/`, a `skills/code-review/SKILL.md` bundle explicitly available only to the reviewer, helper Python under `workflows/lib/`, and a workflow showing a task loop, parallel checks, human choices, and scoped limits; verify the graph and agent availability against checked expected data without per-file manifest lists.
- [x] 5.3 Link documented CLI usage from `README.md` and verify `cargo run -- factory validate --project examples/proposal-factory` succeeds with no Pi, Beads, or model credentials available.
- [x] 5.4 Prove offline validation has no delivery side effects using command and skill-script sentinels and guarded adapter stubs; verify no evaluation worker, declared command, bundled script, harness, Beads, or Git mutation call occurs and the fixture tree is unchanged.

## 6. Integrated acceptance

- [x] 6.1 Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets`; verify all pass and the scenario-to-test checklist has no missing first-slice requirements.
- [x] 6.2 Run `openspec validate define-factory-configuration --strict --no-interactive` and review scope; verify no delivery scheduler, Python runtime orchestration, live Pi/Beads integration, claim service, recovery DSL, TUI, or background delivery daemon was introduced.

## Workflow follow-up

- Review the concrete API, filenames, and interpreter-budget defaults before implementation authorization; direct in-process embedding is already agreed.
- Present implementation results for review; archive only after required acceptance checks and approval.
- Plan runner/local-state, adapter, Beads-coordination, and repository/TUI work as separate changes using the agreed contract in `design.md`.
