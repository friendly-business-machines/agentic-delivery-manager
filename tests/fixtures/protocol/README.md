# JSONL process fixture

`main.rs` is a standalone std-only Rust program compiled once per transport test
process using the existing Rust toolchain. It is not an ADM product binary and is
not automatically installed. Tests launch it with cleared environment and piped
stdin/stdout/stderr; it has no model, credential, network or child-process code.

Its minimal ID/response/event shapes exercise the Pi JSONL framing documented in
the installed `@earendil-works/pi-coding-agent` 1.6.1 RPC/event references. It is a
purpose-built adversarial fixture, **not a recording of a live Pi session or
certification of all Pi 1.6.1 behavior**. Native deployment certification remains
separate from the version/source-matched corpus in `../pi/1.6.1/`.

Cases cover reversed response order, CRLF, split writes, literal Unicode line and
paragraph separators inside JSON strings, stderr pressure, malformed/duplicate-key
JSON, oversized/truncated records, unexpected EOF/response IDs, bounded event-queue
pressure, reserved control requests and deadlines after a caller disappears.

The test helper's `ScopedChild` describes only this controlled fixture. It is not a
production PID-only execution-scope provider. Process exit and transport closure
are not interpreted as backend-wide quiescence or a workflow completion.

`driver-auto`, `driver-pause` and `driver-gated` exercise concrete adapter assembly
with caller-created private session headers, attributable user/assistant history,
one business prompt per pipe, and separate contextual continuation. Gated turns
finish only on explicit per-node release files; `--command wait-exit` similarly
holds an original literal-argv invocation until released. These are deterministic
test controls, not arbitrary execution hooks or an orchestration bridge. Command
modes also exercise real numeric exit, self-signaling and bounded output floods.

The Linux pidfd test scope is restricted to these reviewed no-fork/no-tools
children. Its settlement markers attest fixture semantics only, not real Pi/tool
quiescence. Integration tests separately compare logical graph traces and original
admission counts while preserving crash-tail uncertainty and native generations.
No test launches an installed harness or contacts a model service.
