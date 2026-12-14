# agentic-delivery-manager

**Define agentic delivery workflows in your repository. Validate them offline.**

Agentic Delivery Manager (ADM) is a Rust CLI and library for repository-defined delivery factories, with a TUI planned.

[Documentation](https://friendly-business-machines.github.io/agentic-delivery-manager/) · [Quick start](#try-the-validator) · [Factory configuration](docs/factory-configuration.md) · [Roadmap](docs/roadmap.md)

### At a glance

- **CLI today:** offline factory validation; there is no `adm run` or `adm issue` command.
- **Library:** Tokio runner, durable SQLite state, explicit Pi/command/human adapters, and direct adapters for Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues, and Gitea Issues.
- **Workflow starts:** declared manual and issue-tracker triggers, AND/OR matching, configurable backlog/re-entry behavior, and durable activation recovery.
- **Evidence, not certification:** all six trackers pass fake-transport conformance; installed-tool/live-account compatibility is unverified. A bounded Pi OpenAI-subscription smoke observed completion at low thinking; cancellation remains inconclusive and deployment remains uncertified.
- **Still separate work:** distributed coordination, repository worktrees, and the TUI.

See [safety and scope](#safety-and-scope) before using definitions.

## Try the validator

Requires Rust 1.96 or newer and native C build tools for bundled SQLite. Monty and monty-types are pinned to released version 1.5.0, compatible with that compiler; no SQLite server, CPython, pip installation, Pi, Beads, or model credentials are needed to validate.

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

Python definitions are evaluated **in-process by Monty** into a validated, owned Rust graph. Python is only the definition language; the Rust/Tokio library runner owns execution and concurrency. No evaluator subprocess is launched.

The validator supports agent, command, human-input, and terminal declarations; version-2 first-class `issue` nodes; structured fork/join sections; named branching and task loops; fresh/reusable session policy declarations; and optional task/proposal pathway caps and duration settings. Pure decision helpers can evaluate supplied outcomes, join receipts, and route counters without executing work.

Skills are discovered automatically but must be listed on each agent. Selected bundles and prompts are captured into the resolved factory with deterministic serialization and a content fingerprint. This does not invoke skills or grant permissions.

See [factory configuration](docs/factory-configuration.md), [workflow definitions](docs/workflow-definitions.md), and the [scenario coverage checklist](docs/scenario-coverage.md).

Version 3 adds explicit workflow starting-trigger declarations: manual invocation
and issue-tracker triggers with grouped AND/OR criteria and backlog settings.
See [workflow starting triggers](docs/workflow-triggers.md) and the
[offline definition example](examples/trigger-workflow/.adm/workflows/delivery.py).
Earlier source formats and frozen snapshots retain their legacy contracts.

## Runner library

The [delivery runner](docs/delivery-runner.md) advances frozen graphs through explicit fake execution/context/clock ports. The [local run store](docs/local-run-state.md) preserves visits, questions, nested rounds, scoped counters, sessions, and runtime checkpoints across same-environment restart. Unknown external state blocks progress rather than triggering a blind retry.

```sh
cargo test --test runner_execution
```

The [runner coverage checklist](docs/runner-scenario-coverage.md) maps all 55 execution/state scenarios and includes uninterrupted-versus-restart traces at six boundaries. The independent [adapter checklist](docs/adapter-scenario-coverage.md) maps all 65 adapter delta scenarios, including integrated Pi-fixture/command replacement traces. This is not production proposal delivery or an exactly-once external-effects guarantee.

The separately implemented [execution adapter library](docs/execution-adapters.md)
is archived: bounded service/transport, durable evidence, explicit preflight/authority
and frozen-resource helpers are available. The [compiling embedding example](examples/explicit_live_preparation.rs)
is inert by default. `PiDriver` supports the pinned Pi 1.6.1 Linux profile only with
an explicitly supplied conformant scope and authority; deployment remains uncertified
after the bounded partial subscription smoke. Literal-argv commands use explicit
command authority and scope; the human gateway exposes only existing durable
workflow questions, not a production UI. The requested harness inventory is not a claim that all ten are supported.

## Explicit issue integrations

Opt into `schema_version = 2` for frozen named connections and inert `issue(...)`
declarations. The embedding explicitly composes direct Rust adapters, credentials,
bindings, workspace capabilities, and any existing execution delegate. No command
wrappers, automatic pickup/claims/closure, or query-to-task inference are added.
Users configure their own harness tools, MCP servers, authentication, and permissions;
an ADM connection does not configure Pi or another harness.

```sh
cargo run -- factory validate --project examples/issue-workflow
cargo run --example issue-runner # disposable fakes only; no tracker access
```

See [operations and version policy](docs/issue-tracker-operations.md),
[provider support and native limitations](docs/issue-provider-support.md),
[explicit library construction](docs/issue-runner-library.md), and
[verification/evidence boundaries](docs/issue-verification.md).
Frozen version-1 factory/header bytes and fingerprints remain unchanged. Legacy
run stores remain inspectable; execution requires the existing explicit migration
before resume. Store format 2 is independent of factory/header versions 1 and 2.
There is no automatic migration or exactly-once remote-effects guarantee.

## Safety and scope

Definition loading exposes no host filesystem, environment, network, Beads, shell, or harness callbacks. Imports are limited to the supplied declaration API and captured local helpers. Source/result size, interpreter execution time, recursion, and graph size are bounded.

**Interpreter memory is intentionally uncapped.** Even package-free Python can allocate large lists or strings. These limits are not OOM/crash isolation, an OS sandbox, or a hard compilation timeout. Definition code should be reviewed before use.

A structurally valid factory is not proof that it can run or that its commands are safe. The explicit foreground library can poll configured issue triggers; validation alone never activates it. There is currently no `adm run`, production status frontend, automatic agent-session service, claim heartbeat, or delivery daemon.

## Documentation development

The documentation site uses [Zensical](https://zensical.org/). With [uv](https://docs.astral.sh/uv/) and Python installed, create an isolated environment and preview it from the repository root:

```sh
uv venv .venv
uv pip install --python .venv/bin/python -r requirements-docs.txt
.venv/bin/zensical serve
```

Open the local URL printed by the server. To build the static site into `site/` instead, run:

```sh
.venv/bin/zensical build --clean
```

GitHub Actions builds pull requests and deploys pushes to `main` (or manual runs on `main`) to [GitHub Pages](https://friendly-business-machines.github.io/agentic-delivery-manager/). A repository administrator must select **Settings → Pages → Build and deployment → Source → GitHub Actions** before the first deployment. A successful local build does not confirm that Pages is enabled or deployed.

## Development

Use OpenSpec: propose → review → apply → verify → archive. Main specs describe archived capabilities; implemented changes awaiting review/archive remain under `openspec/changes/`. This development process is not imposed on users' factories.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
openspec validate --specs --strict --no-interactive
```

The separate workstreams are recorded in the [delivery roadmap](docs/roadmap.md). Execution adapters and issue integrations are implemented and archived; production deployment and distributed coordination are not certified by combining them. Each later stage needs its own reviewed OpenSpec change before implementation.

The broader agreed delivery contract and deferred implementation areas are preserved in `openspec/changes/archive/2026-12-12-define-factory-configuration/design.md`.
