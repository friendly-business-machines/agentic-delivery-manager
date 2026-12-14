# Agentic Delivery Manager

**Repository-defined agentic delivery workflows, with explicit boundaries.**

Agentic Delivery Manager (ADM) is a Rust CLI and library for defining and validating delivery factories. Its library provides a Tokio runner, durable local state, and explicit execution and issue-tracker adapters.

!!! note "Current status"
    The CLI currently validates factories offline. There is no `adm run` or `adm issue` command, and production deployment and distributed coordination are not certified. See the [roadmap](roadmap.md) for scope and remaining work.

## Get started

With Rust 1.96 or newer and native C build tools installed:

```sh
cargo run -- factory validate --project examples/proposal-factory
```

Validation needs no SQLite server, Python, Pi, tracker credentials, or model credentials. Learn how to [configure a factory](factory-configuration.md) and [define workflows](workflow-definitions.md).

## Explore

- **Run workflows:** Understand the [runner](delivery-runner.md), [local run state](local-run-state.md), and [execution adapters](execution-adapters.md).
- **Connect issue trackers:** Review [operations](issue-tracker-operations.md), [provider support](issue-provider-support.md), and [verification boundaries](issue-verification.md).
- **Understand the boundaries:** Read the [project README](https://github.com/friendly-business-machines/agentic-delivery-manager#safety-and-scope) and [roadmap](roadmap.md). Definition validation is not a sandbox or proof that commands are safe.
