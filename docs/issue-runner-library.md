# Constructing the issue runner library (fake-only example)

This is an embedding API, **not** a production delivery frontend. [Backlog.md](issue-backlog-md.md)
[Beads](issue-beads.md), [GitHub Issues](issue-github.md), [Linear](issue-linear.md),
[GitLab](issue-gitlab.md), and [Gitea](issue-gitea.md) pass fake conformance and
integrated fake runner acceptance. See the [verification record](issue-verification.md).
No live provider smoke verification is claimed. The [native-process boundary](issue-native-process.md)
requires an embedding-provided tracked scope. The
[bounded HTTP transport](issue-http-transport.md) alone is not a live provider
integration. No `adm run`
or `adm issue` command, real command adapter, or harness setup is added here.

Run the complete disposable example:

```sh
cargo run --example issue-runner
cargo test --example issue-runner
```

[`examples/issue-runner.rs`](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/issue-runner.rs) loads the existing
[first-class workflow](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/issue-workflow/.adm/workflows/review.py), uses
private temporary state/workspace directories, and constructs:

1. `FrozenRun` with explicit run, opaque proposal, project, and environment IDs.
2. A fake `IssueExecutor`, with **no** agent/command delegate in `IssueExecutionMux`.
3. An explicit `CredentialPort` that returns a fake value without reading the
   environment. Merely declaring an environment-variable reference does not
   enable environment access; real embedders choose their credential resolver.
4. An explicit `IssueBindingPort` for the proposal. The query returns candidate
   issue **23**, but the separately supplied proposal binding targets issue **12**.
   Neither an opaque `ProposalId` nor query output is parsed into a target.
5. `DirectoryWorkspace` from a caller-selected `cap_std::fs::Dir` capability,
   shared through `with_workspace`, with two bounded filesystem workers.
6. The existing `Runner::spawn`, a context port, injected clock, and positive
   execution limits. All graph/operation identities remain runner-owned data.

The query receipt is durably saved and published before the example observes the
human gateway. Its `record` choice is a **scripted fixture input**, not built-in
ADM policy. A real embedding supplies its own human input/UI and task context.
No task is chosen, claimed, closed, or synchronized automatically.

## Explicit reconciliation, not a retry

The fake service completes the declared comment once, retains a receipt keyed to
the original prepared request, and simulates losing its response. The runner:

- records uncertainty, takes no failure/success route, and does not post again;
- supports offline `RunStore::inspect_issue` without querying the service;
- refuses to claim a clean shutdown while the effect is unresolved.

After the first controller releases its writer, the example explicitly opens the
store, checks the retained service request against the immutable prepared request,
and calls `reconcile_issue_result`. The attestation supplies current writer epoch,
expected revision, run/visit/operation/request attribution, sanitized provenance
and result, and completion/quiescence evidence. The result and provenance commit
together. This is an embedding-authorized trust assertion, **not** proof inferred
from a matching issue title, a file, missing local handles, or a local lock.
Real embedders must authorize attesters and establish usable evidence; do not copy
the fixture's in-memory proof mechanism as a live provider guarantee.

The new controller publishes the original comment receipt, preserves the earlier
administrative hold, and resumes only after an explicit `Control::Resume`. It
finishes with exactly **one list and one comment call**, two exact receipt files,
and no harness sessions. Result publication/receipt replay never calls the tracker
again. See [publication recovery](issue-tracker-operations.md#result-artifact-publication-and-recovery)
for collision repair, sidecars, deadlines, and filesystem prerequisites.

## Production boundaries

- The example's temporary-directory cleanup is safe only because every provider
  operation is fake. Real embedders must retain/protect state and recovery evidence.
- Caller-supplied project/environment identities and directory capabilities are a
  trust contract, not hardware attestation or distributed fencing.
- Credentials never configure a harness. Users supply agent tools, permissions,
  authentication, MCP servers, and harness configuration themselves.
- There is no exactly-once remote-effects promise or automatic lifecycle policy.
- The example is included in `cargo test --all-targets`; passing it is not live
  tracker compatibility or permission/topology verification.
