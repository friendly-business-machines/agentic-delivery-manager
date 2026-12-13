# Explicit issue review: declaration example

Validate without credentials, tracker tools, or network access:

```sh
cargo run -- factory validate --project examples/issue-workflow
```

This example defines first-class issue operations, not command wrappers. It lists
a bounded page of issues, waits for a human choice, and explicitly posts a finding
to the proposal's separately supplied issue binding. Query results do not select a
task or establish ownership. An empty page is not interpreted as delivery complete.
No terminal or agent outcome closes an issue automatically.

This is **not a live delivery demo**. The version-2 operation journal, explicit
bindings, request-file preparation, result publication, direct Rust execution,
and all six provider adapters are implemented and pass fake conformance and
integrated runner checks. Installed-tool/live-account compatibility is not
verified. There is no `adm run` or `adm issue` command. Runtime credentials and an explicit native
proposal issue binding must be supplied by the embedding; `ProposalId` itself is not a GitHub issue number. The human gateway is
also an execution concern, not a prompt issued during validation.

`example/project` is a placeholder scope. Do not substitute production credentials
or expect validation to check permissions, provision tools, or discover issues.
Result artifacts are declared here but are not created by validation. The
`{run}/{token}/{visit}` path keeps results attributable to individual visits.

If an agent step is added, configuring that harness's tracker tools, permissions,
and authentication remains the user's responsibility. An ADM connection does not
supply agent tools or an MCP server.

Run `cargo run --example issue-runner` for a disposable, fake-only embedding of
this graph, including explicit bindings, artifacts, and lost-response
reconciliation. It does not contact a tracker or configure a harness. See the
[library walkthrough](../../docs/issue-runner-library.md) and
[issue-operation guide](../../docs/issue-tracker-operations.md) for construction,
input/settings contracts, and implementation boundaries.
