# Proposal

## Why

The durable runner is implemented and archived, but only fake execution adapters exist. Users want ten harness families; the [research](research.md) shows that safe integration requires explicit capability, session, permission, completion and quiescence contracts rather than treating every CLI as an interchangeable process.

## What Changes

- Introduce an explicitly constructed live-adapter library alongside inert fakes updated to the same execution contract. Preflight the selected frozen workflow against installed adapters, supported protocol/version profiles, launch authority and selected-skill isolation before any live node starts. Require an embedding-provided execution-scope mechanism, with no permissive PID-only default.
- Add a shared harness capability/evidence contract, bounded subprocess transport and independently durable operation/session journal. Preserve intent-before-effects, receipt-after-persistence, original identities, effective pauses, and fail-closed recovery; do not promise exactly-once external effects.
- Deliver **Pi first** through native JSONL RPC, with frozen instructions, isolated captured skills, explicit model/tool authority, correlated outcome envelopes and evidence-based stop/recovery.
- Add real literal-argv commands and a library gateway for existing durable human questions. Preserve mechanical command routes and distinguish post-launch signal termination from launch failure; cancellation does not authorize replay.
- Record all ten requested targets and proposed follow-on batches: Pi; Claude Code; Codex; GitHub Copilot CLI; OpenCode; Google Antigravity CLI; Grok Build/formerly Cursor CLI (one family); Kimi Code; Qwen Code; DeepSeek Harness. **Only Pi becomes a dispatchable harness in this change.** Others remain explicit pending targets, never aliases to Pi or untested wrappers. This batching is proposed for review, not a reduction of requested product scope.
- Add credential-free protocol/process conformance tests, crash/storage/stop regressions, archive-safe scenario coverage and separately opt-in live smoke checks.
- **BREAKING (public library/data compatibility):** replace key-only inspection/stop APIs with epoch- and generation-bound controls and update all callers/fakes directly, without compatibility shims, as confirmed for this unreleased WIP. Enrich command-termination representation as necessary to preserve real signal facts; retain the separately specified explicit durable-format read/migration guarantees rather than reinterpret existing records.

Out of scope: implementations of the other nine harness adapters, full interactive human UI, `adm run`, automatic installation/login/update, Beads selection/ownership, Git/worktree operations, configuration replacement, production proposal delivery, TUI, daemon, and Python scheduling. The human gateway is an embedding API, not the final operator frontend.

## Authorized subscription-smoke follow-up

The operator approved reusing the existing OpenAI subscription login, low thinking, at most three short smoke calls, and a disposable container from an existing image (no pulls, privileged mode, repository mount or Docker-socket mount). Add an explicit short-lived access-only OAuth lease: no source-login writes, refresh-token copying, interactive login, API-key conversion or automatic fallback. Pin low thinking in a distinct immutable Pi profile and verify it before prompting. Keep existing profile/durable-record meanings intact. The Docker integration is an explicitly selected no-tools smoke scope, not a production default or portable isolation engine. Record inconclusive/failed evidence honestly; deployment certification remains pending until demonstrated.

## Capabilities

### New Capabilities

- `execution-adapters`: Explicit live dispatch, capability preflight, lifecycle/evidence translation, bounded transports, real command execution, human-question gateway and adapter conformance.
- `pi-harness-integration`: Pi RPC sessions, frozen prompts/skills, correlated declared outcomes, isolated launch profiles and honest cancellation/continuation.

### Modified Capabilities

- `delivery-execution`: Replace the completed runner delivery's fake-only scope restriction with bounded explicit adapter selection while preserving inert fakes and offline validation.
- `local-run-state`: Add versioned durable adapter evidence and launch/session bindings, without weakening transactional runner state, local ownership or uncertainty handling.

## Impact

Proposed implementation affects `src/runner/ports.rs`, `records.rs`, `reducer.rs`, relevant coordinator integration, `src/decisions.rs`, `src/run_store/mod.rs`, and new `src/adapters/` library modules and tests. Enable Tokio process/I/O features without introducing a Python or Node scheduling bridge; audit any platform process-scope dependency against Rust 1.96. Keep factory schema, Python declaration API and validator CLI behavior unchanged. Live callers explicitly supply working directories, authority, supported profiles, execution-scope providers and credential references; private journals/session files may contain sensitive task data. No implementation, main-spec sync, archive, commit or push is authorized by this proposal.
