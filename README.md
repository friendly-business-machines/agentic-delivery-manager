# agentic-delivery-manager

A Rust CLI/TUI project for delivering Beads proposals through repository-defined agentic factories.

**Current implementation: factory definitions and offline validation only.** Delivery execution, the Pi harness adapter, Beads coordination, worktrees, and the TUI are follow-on changes.

## Try the validator

Requires Rust 1.96 or newer. Monty and monty-types are pinned to released version 1.5.0, compatible with that compiler; no CPython, pip installation, Pi, Beads, or model credentials are needed to validate.

```sh
cargo run -- factory validate --project examples/proposal-factory
```

From a configured project:

```sh
adm factory validate
```

Validation returns zero on success and nonzero with source-aware diagnostics on invalid input. `--project` selects a directory explicitly; ADM does not search parent directories.

## Define a factory

```text
.adm/
  project.toml
  agents/              # discovered YAML definitions
  prompts/             # agent-referenced Markdown
  skills/              # SKILL.md bundles; availability is explicit per agent
  workflows/           # discovered Python workflow entrypoints
    lib/               # importable helpers, not workflow entrypoints
```

`project.toml` contains settings, not an inventory of files:

```toml
schema_version = 1
name = "my-project"
```

Python definitions are evaluated **in-process by Monty** into a validated, owned Rust graph. Python is only the definition language; the future Rust/Tokio runner owns execution and concurrency. No evaluator subprocess is launched.

The validator supports agent, command, human-input, and terminal declarations; structured fork/join sections; named branching and task loops; fresh/reusable session policy declarations; and optional task/proposal pathway caps and duration settings. Pure decision helpers can evaluate supplied outcomes, join receipts, and route counters without executing work.

Skills are discovered automatically but must be listed on each agent. Selected bundles and prompts are captured into the resolved factory with deterministic serialization and a content fingerprint. This does not invoke skills or grant permissions.

See [factory configuration](docs/factory-configuration.md), [workflow definitions](docs/workflow-definitions.md), and the [scenario coverage checklist](docs/scenario-coverage.md).

## Safety and scope

Definition loading exposes no host filesystem, environment, network, Beads, shell, or harness callbacks. Imports are limited to the supplied declaration API and captured local helpers. Source/result size, interpreter execution time, recursion, and graph size are bounded.

**Interpreter memory is intentionally uncapped.** Even package-free Python can allocate large lists or strings. These limits are not OOM/crash isolation, an OS sandbox, or a hard compilation timeout. Definition code should be reviewed before use.

A structurally valid factory is not proof that it can run or that its commands are safe. There is currently no `adm run`, automatic issue pickup, live status update, agent session, claim heartbeat, or delivery daemon.

## Development

Use OpenSpec: propose → review → apply → verify → archive. Main specs describe completed behavior; active changes live under `openspec/changes/`. This development process is not imposed on users' factories.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
openspec validate --specs --strict --no-interactive
```

The broader agreed delivery contract and deferred implementation areas are preserved in `openspec/changes/archive/2026-12-12-define-factory-configuration/design.md`.
