# Genuine pre-issue-operation version-1 fixtures

These were produced by compiling an unmodified `git archive` of commit
`495872cc3f660f547dd78fc70fd9f0c373793154` (tree
`fe4c70fd5d9fddd3eef990087f8856643fccbf06`) with its original `Cargo.lock`.
Only `generator.rs` was added as an example executable in that temporary source
export. The current crate was **not** used to generate saved state.

`provenance.json` records compiler identity, source revision, original lock digest,
and SHA-256 digests for the capture source and outputs. `source-Cargo.lock` is the
original lock, not a restriction on later dependency changes in the current crate.

- `factory.canonical.json` / `factory.fingerprint`: the original example factory's
  canonical snapshot and original content fingerprint.
- `frozen-run.json`: the original runner header for a small command/human/command
  graph, including its captured original definition API.
- `run.sqlite3`: the original closed, checkpointed SQLite store. Tests copy it to a
  private temporary run directory; never open or mutate the committed file directly.
- `interrupted-state.json` / `history.json`: original durable pause and history.
- `interrupted-trace.json`: the one fake command start before the pending question.

The generator uses only original `FakeExecutor`, `FakeContexts`, and `ManualClock`.
No declared commands run. It completes `before`, stops at a pending human question,
and shuts down cleanly. History includes the completed `before` visit and the
unfinished `hold` visit. On resume, the question identity must survive and only
`after` may start. These are same-environment local restart fixtures, not ownership
claims, live tracker receipts, or cross-environment recovery evidence.

Reproduction (from the repository, with Rust 1.96+):

```sh
base=$(mktemp -d)
git archive 495872cc3f660f547dd78fc70fd9f0c373793154 | tar -x -C "$base"
cp tests/fixtures/issue-legacy-v1/generator.rs "$base/examples/capture_issue_legacy.rs"
cargo run --locked --manifest-path "$base/Cargo.toml" \
  --example capture_issue_legacy -- /absolute/path/to/disposable-capture
```

Do not regenerate expected fixtures with the new implementation to make a
compatibility regression disappear. SQLite bytes may vary between independent
captures; compare canonical payloads and logical traces, and record new provenance
explicitly if a capture is deliberately replaced.
