# Proposal

## Why

The factory needs a validated definition contract before agentic-delivery-manager can deliver proposals. Users should be able to author reusable Python workflows without putting scheduling, concurrency, or delivery actions inside Python.

## What Changes

- Introduce versioned TOML project settings with convention-based discovery of reusable YAML agents, Python workflows, local helpers, and Agent Skills bundles. Markdown prompts are resolved when referenced; individual files need no manifest registration.
- Require each agent to explicitly list its available skills, defaulting to none. Validate skill references and capture selected bundle contents without invoking skills or granting tool permissions.
- Evaluate Python definitions with Monty embedded directly in ADM's process, then normalize and validate inert workflow data as a Rust graph. No evaluator subprocess or Python worker pool is introduced, and definition evaluation performs no delivery actions. Interpreter memory is deliberately uncapped; time, recursion, and source/result-size limits remain.
- Define agent, command, human-input, and terminal nodes, plus prescribed fork/join control structures, named-outcome transitions, and task-delivery loops.
- Represent optional pathway-traversal and workflow-duration limits, task/proposal counter scopes, configurable limit handling, and per-node session policy. Fresh agent sessions and exclusion of human waiting from runtime limits are defaults.
- Provide a Rust library, an offline validation CLI, source-aware errors, and examples. Preserve the resolved definition as a data-only value suitable for later freezing and persistence.
- Record the agreed execution contract and follow-on boundaries in the design, rather than implementing the scheduler in this change.

Python constructs the graph; Rust owns delivery execution. The future scheduler uses Rust/Tokio for concurrency, not Python coroutines, threads, or an event loop. No live Beads query or agent result changes graph construction during definition loading.

Concrete filenames, builder signatures, field names, CLI spelling, and evaluation-budget values in the design are proposed interfaces for review. This change refines the existing definition/validation intent; it does not implement the entire delivery product.

Out of scope: node execution; Tokio delivery scheduling; Pi integration or adapter transports; Beads selection, claiming, heartbeats, reclaim, and journaling; session/run persistence; worktree creation and merging; configuration-update commands; runtime recovery; a TUI; and background delivery services. Configurable pickup and factory-defined endpoints remain product requirements for follow-on changes. Users' factories need not use OpenSpec.

## Capabilities

### New Capabilities

- `factory-configuration`: Load project settings, agents, Markdown prompts, explicitly selected skills, and bounded Monty-evaluated Python definitions; validate without delivery side effects.
- `workflow-definition`: Describe and validate a harness-neutral Rust graph with heterogeneous nodes, prescribed parallel sections, loops, scoped pathway limits, runtime settings, and explicit completion.

### Modified Capabilities

None. No main capability specs or application implementation exist yet.

## Impact

- Introduces the initial Rust package, a narrowly scoped workflow-definition API, a Monty evaluation boundary, and a data-only graph model reusable by later CLI/TUI and execution layers.
- Adds TOML/YAML parsing and pinned Monty dependencies; no CPython installation, pip environment, live Beads database, installed harness, or model credentials are required for validation.
- Replaces the earlier draft's YAML workflows, per-file manifest registry, approval-only gates, mandatory node-visit limits, and sequential-only restriction. No released configuration needs migration.
- Does not add automatic command retries, structured node-output binding schemas, custom node plugins, workflow-defined recovery paths, or cross-environment session restoration.
