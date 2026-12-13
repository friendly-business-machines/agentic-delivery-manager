# Design

## Context

See [proposal.md](proposal.md) for motivation and scope and [research.md](research.md) for primary-source evidence, the ten-target matrix, and proposed subsequent batches.

The current runner owns graph transitions and durable acknowledgement. `ExecutionPort` already supplies start/inspect/reattach/suspend; requests contain stable identities, context, lineage and selected skills. Human questions already commit through `Control::Choice`. `RunStore` has exclusive local ownership, strict v1 decoding and a native-thread writer. Current adapters are fakes; there is no process transport, native-session map, launch policy, allowed-outcome dispatch field, or live execution frontend. Tokio lacks its process/I/O features in the current manifest.

Research establishes protocol diversity and incomplete equivalence between prompt completion, cancellation, process exit and quiescence. Pi's locally inspected 1.6.1 documentation is a candidate baseline, not an already certified release profile. The other nine targets are not made dispatchable by being listed in a registry.

Confirmed constraints: Python defines and Rust schedules; graphs/outcomes and task contexts are explicit; selected skills grant no authority; fresh visits default to fresh sessions; interrupted visits retain identity; commands do not automatically retry; durable pause requires quiescence; downtime/effective pauses are excluded from runtime; local ownership is not Beads ownership. The decisions below are proposed implementation choices for review, not additional user-confirmed requirements.

## Goals / Non-Goals

**Goals:**

- Compose live ports with the existing coordinator without a second scheduler, a Python/Node orchestration bridge, or implicit execution during validation.
- Make effect admission, native bindings, receipt replay and uncertainty independently inspectable and bounded.
- Deliver a version-profiled Pi RPC adapter, literal-argv command adapter and library human gateway, using contracts extensible to later native/ACP/HTTP adapters.
- Make incomplete cancellation and nonresumable interruption representable instead of weakening the runner's stop guarantees.

**Non-Goals:**

- Universal CLI compatibility, all nine remaining harness implementations, arbitrary ambient harness customization, or process/session restoration on another machine.
- A portable OS sandbox or isolation engine, an implicit detached supervisor/daemon, global credential management, retrying business work, or backend-side exactly-once effects.
- A frontend for arbitrary model questions/permission dialogs. The gateway addresses declared workflow human nodes; unexpected native questions are denied or surfaced as unsupported, not invented graph nodes.

## Decisions

### 1. A separate explicit live-library entry point

Add proposed `src/adapters/{mod,registry,profiles,service,transport,journal,skills,pi,command,human}.rs`. Names are implementation suggestions; behavioral boundaries are in the delta specs. Keep `Runner::spawn` and inert fakes usable without live configuration. A `prepare_live` constructor receives the frozen run, committed local writer/epoch binding, an explicit registry, working directory, launch authority, credential resolver and execution-scope provider. It prepares a live `ExecutionPort` for the existing runner. It is never called by loading, validation or read-only run inspection.

Preflight all executable nodes in the selected workflow, including fork branches and limit/runtime handlers. Check adapter registration, supported executable/protocol profile, session policy, exact skills, explicit model/authority and noninteractive credential readiness. Verify working-directory identity and materialization limits. Only after every prerequisite passes can workflow effect admission start. Recheck operation-sensitive bindings at launch/attach to avoid relying on a stale preflight result. Harmless version/capability probes are explicit preparation, isolated and bounded; they are not workflow prompts or permitted during offline validation.

Only `pi` is supplied as a live harness adapter. Other catalog entries are pending with researched candidate transports and reasons, not executable templates or aliases. Unknown identifiers remain legal structural factory data but fail live selection without an explicitly supplied adapter. Grok Build/formerly Cursor is one target family; legacy binary aliases require evidence rather than automatic translation.

**Alternative rejected:** teaching the loader a fixed harness enum or automatically invoking the string in `Agent.harness`; that would break offline extensibility and turn configuration into execution authority.

### 2. Immutable launch and operation envelopes

Extend the ephemeral agent dispatch data with the node's allowed outcomes; no factory-schema change is required. Resolve each request against an immutable prepared launch binding containing canonical working-directory identity, project/environment, adapter/profile version, executable identity, model/tool authority and credential-reference identity. Persist a canonical nonsecret digest with the existing run/operation/visit/session/context/lineage payload. Epoch is a separate ownership field, not a reason to change the operation payload digest.

Confirmed during implementation review: this is an unreleased WIP; Rust caller/fake API compatibility is not a constraint. Replace key-only inspection/stop signatures directly with explicit operation-key/controller-epoch requests and owned control futures; update every implementation and test rather than adding legacy forwarding methods. Bind the native attempt/generation synchronously at method construction, before deferral or queueing. A bound control must either address that original generation or fail stale, never look up a newer continuation by key after an await. Owned-service queue generations must be checked before backend effects as well as before accepting their results. Epoch handoff verifies/rebinds durable immutable operations without opening admission or implying resume. These source API changes do not relax the separately specified durable-format read/migration guarantees.

Bind a native session before prompting where the protocol allows caller-selected IDs. Pi's native ID is an opaque safe encoding or mapping of the ADM session, never a path assembled from arbitrary task text; use an owned absolute session directory. Native operation identifiers learned after acceptance are durably associated as soon as known. The admission window before they are known remains explicitly uncertain.

The model receives frozen instructions and a delimited context/outcome contract. Proposed final text contract is exactly one JSON object:

```json
{"version":1,"run":"run-id","operation":"operation-id","visit":"visit-id","outcome":"declared-name"}
```

Reject duplicate/unknown keys, multiple results, excessive size/depth, wrong identities, undeclared outcomes, fenced/partial JSON and success inferred from prose. The adapter selects the final authoritative assistant text for this correlated prompt, not a cached previous assistant message or a streamed delta. A result remains provisional until the profile establishes terminal execution and operation quiescence. This is routing evidence only, not a node-output/input binding system or proof that the business work was correct.

**Alternative rejected:** relying on exit zero, native `SUCCESS`, guessed `approved` text, or terminal JSON found in a tool result.

### 3. One owned service per prepared run; durable evidence is separate

Implement the live port as a bounded, owned Tokio service. Port futures are cancellable clients of that service, not owners of child lifetimes, receipt storage, or stop authority. A priority control lane remains available when bulk output or completion delivery is backpressured. A required `LiveDriver::bind_prepared` handoff supplies the verified durable record before native constructors; the registry accepts these prepared drivers, not an optional/default binding path. This lets constructors capture admission/generation authority without hashing large frozen resources or doing I/O. Explicit replacement preparation claims current-epoch records before routing controls. Do not hold locks across protocol or persistence waits. Dropping a recovery inspector must not destroy the service's ability to stop the original operation; preserve the existing coordinator's preemption fixes.

Use one private, independently versioned `adapter.sqlite3` journal per live run, with its own exclusive local writer and bounded native-thread command queue, reusing the store's proven transaction/strict-decoding/private-path patterns rather than tying lifetime workers to Tokio's blocking pool. Bind it to the frozen run and verified project/environment. Initial journal registration is explicit; an expected missing journal is an error, never auto-created on recovery. A service retained by an embedding host can survive replacement of a runner actor; an ADM process crash is not promised to leave a separate service alive. There is no detached guardian daemon. Explicit native-owner shutdown still attempts the exact retained scopes if newer verified epochs fence old controller calls, marks command interruption before physical stop, and retains uncertainty on repeated cleanup after pipe removal; it does not convert host cleanup into an uncommitted pause/completion.

Conceptual per-operation progression:

1. `registered/prepared` records the immutable request.
2. Commit `admitting` before a spawn, prompt or continuation can have an external effect.
3. Commit native acceptance and attributable identities when known.
4. Record terminal/interruption/unknown evidence and the complete receipt durably.
5. Deliver a receipt to the runner; retain it until `ReceiptAck` confirms persistence or exact duplication.
6. Journal the acknowledged revision; a crash before this final write can safely redeliver the same receipt.

The runner intent and journal are separate transactions, not a distributed atomic commit. Launching is gated by both the committed runner intent and journal admission. An intact registered journal plus exclusive ownership can prove the absence of admission; a missing record in an unverified, replaced or corrupt journal cannot. The crash between `admitting` and a known native acceptance is `Unknown` unless native evidence resolves it. No attempt is created to repair that uncertainty.

Owned native input facts are distinct from controller permission: a pump may report acceptance/observation after actor replacement only against the exact already-admitted scope, RPC reference and frame digest. Such facts cannot admit/replay input, change generation or route the graph. The journal worker publishes its highest verified actual run-writer epoch before replying to reads/mutations, including stale-write errors; bound native controls check that epoch before fencing or callbacks, not only a potentially stale driver cache. A retained multi-phase handle must validate before closing its fence even when cleanup constructs the stop after an ownership handoff.

Store native identity, request/profile digests, bounded protocol evidence, stop/resumability facts and unacknowledged receipts; do not store credential values. Retention cannot remove unresolved operations or unacknowledged receipts. If disk/record limits prevent safe admission or receipt persistence, stop advancement and attempt suspension rather than evicting authoritative evidence. Scope retained native session/transcript data as private sensitive task data.

### 4. Required execution-scope evidence, not a PID-based pause claim

Require an injected `ExecutionScope` provider for live process-capable profiles. It owns an attributable scope instance, controls effect admission, launches or adopts the process, closes future admission, observes managed activity and provides stop/quiescence evidence. A trusted embedding host may supply an OS-contained process job, container, or backend-specific owned scope. This change defines and tests the provider contract but does not invent a cross-platform isolation engine or silently select Docker, cgroups, a privileged setup command, or a user shell.

There is **no permissive production default**: missing scope support is a preflight error. A provider must cover the work the selected tools can create; accepting an operator-supplied provider is an explicit trusted integration boundary, not accepting a boolean saying a PID is idle. Native protocol settlement augments, not replaces, that evidence. Conformance helpers exercise the contract with controlled local children and adversarial scope fixtures; an actual deployment must supply a provider appropriate for its process-capable tools and host. Unsupported hosts/profiles fail live preflight while offline validation and fake execution remain available. This is an intentional embedding requirement of the proposed first batch.

At stop, close new input, retries/follow-ups and other future admission first; send native cancellation; keep consuming authoritative output and scope observations. Report quiescent only when the native supported contract and required managed scope agree. A detached/remote task outside that evidence, a grace timeout, PID reuse or an unavailable observer is `Unknown`, not `Suspended`. The existing runner continues charging cancellation delay and withholds its runtime handler and durable-pause acknowledgement.

`Suspended` is evidence of quiescence, not an unconditional promise of resumability. Persist whether the original operation is continuable. Explicit resume may continue proven agent work in the original bound session; an irreversibly terminated command returns a reconciliation reason instead of executing again. Automatic reconciliation cannot clear an existing effective pause or administrative hold.

**Alternatives rejected:** parent kill/reap as universal descendant proof, SIGSTOP as portable pause, an unsafe approval switch to bypass missing evidence, or treating cancellation of a Rust future as backend cancellation.

### 5. Bounded transport and connection recovery

Use Tokio process and async-I/O facilities with continuously drained stdout/stderr and a single correlated protocol writer. Pi records split on LF, with optional preceding CR removed; Unicode U+2028/U+2029 inside strings are not record separators. Restrict record bytes, final outcome bytes/depth, outstanding requests, event/control queues, retained diagnostics, prepared resources and total session/process slots. Do not block the pipe reader on a full UI/log queue or an unacknowledged receipt; journal/terminate/fail closed on bounded storage pressure while stop controls stay available.

Proposed initial implementation limits: 1 MiB per protocol record, 64 KiB outcome envelope, 1 MiB retained diagnostic tail per stream, 32 outstanding control requests, 128 transport event slots, and at most the configured runner capacity in live operation slots. Idle reusable native processes are also charged against an explicit session-process budget and can be closed only once proven idle with their binding preserved. Bound zero/overflow and budget exhaustion are validation errors, not silent drops. These numbers are proposed defaults, not confirmed product requirements. Native live-process slots and retained scope metadata have separate bounds: the latter uses the retained-record budget so a durably quiescent abandoned visit cannot block a single-slot runtime handler. Reaped Pi pipes/native slots may be released after durable joint quiescence while the journal and scope binding remain intact; a validated historical native stop checkpoint is still paired with fresh independent scope evidence, never inferred from a session file.

Connection setup/control deadlines are separate from the runner's workflow timer. Propose a 10-second setup/control deadline and at most two pre-admission connection retries with bounded backoff. A retry is allowed only when no prompt/spawn/continuation can have been accepted; otherwise inspect under the original key. Reconnection can subscribe/query, never blindly repeat work. Stop requests preempt reconnect backoff, with no queue/mutex dependency on the stalled client.

**Alternative rejected:** a universal text wrapper, unbounded line buffering, reparsing stderr as protocol, and automatic retries around non-idempotent prompt or process start.

### 6. Pi RPC launch, resources and session lifecycle

Use the inspected 1.6.1 RPC documentation as the initial implementation target, then certify the actual executable/profile with recorded fixtures and explicit smoke evidence. Pin the tested profile; do not assume every older/newer Pi emits the same settlement events. Launch with explicit `--mode rpc`, session identity/directory, provider/model, tool selection, and version-appropriate resource controls. Use `PI_CODING_AGENT_DIR` for private configuration, explicitly supplied credential references, and no ambient package settings. Disable discovered extensions, MCP, skills, templates/themes and context files; use `--no-approve` rather than globally approving a repository. Set explicit session-directory overrides to avoid Pi's early project session-directory lookup. Suppress incidental update/version/catalog activity through documented controls, without disabling the explicitly configured model service.

Materialize selected bundles from frozen `Skill.files` in a private generated directory using safe native relative paths, exclusive/no-follow creation and checks against absolute paths, traversal, collisions, platform encodings and symlink replacement. Preserve arbitrary file bytes, including `SKILL.md`; verify existing content/digests before reuse. Preserve the loader's distinction between nested separators and literal Unix backslashes; reject paths unrepresentable on the target host instead of normalizing them into collisions. V1 captured no execute bits: do not infer them. Pass `--no-skills` plus only the selected explicit `--skill` paths, including the empty case. Compare native discoverable skill inventory with the selection before prompting. No script runs during preparation.

Use uniquely correlated RPC IDs and subscribe before sending `prompt`. Acceptance is not completion. Track the authoritative assistant message for that operation, and wait for `agent_settled` plus scope proof before releasing the parsed result. Disable or explicitly bound native automatic retry; do not confuse it with ADM's pre-admission connection retries. Ambient extensions and MCP remain disabled because they can introduce independent work and authority.

An idle RPC response can overtake the owned event pump's metadata commits. Inspection waits within its existing deadline for correlated acceptance/settlement attribution; it may overlay only exact input facts that the pump has already committed onto an older immutable inspection snapshot. Idle alone never supplies those facts, and missing/error/invalid results remain unresolved without reprompting. Reserved cancellation remains independent of that ordinary inspection wait.

Stop: close adapter prompt admission, clear Pi steering/follow-up queues, abort retry/active work as appropriate, and obtain correlated idle/settled and scope evidence. Do not claim stop from `get_last_assistant_text`, a prompt response or `agent_end`. If the process disappears before proof, inspect journal/native state and preserve uncertainty.

For a fresh visit allocate a distinct owned native session. For eligible sequential `reuse_task`, reuse only the durable matching binding after the prior operation is settled; serialize mutable-session use. Interrupted visits retain their session and operation. A permitted continuation gets its own journaled control-attempt identity and a contextual continuation instruction, not the original prompt blindly resent. Lost continuation acceptance is uncertain and cannot be repeated automatically. Session restoration without attributable operation evidence remains blocked. The implemented continuation path requires positive accepted/observed input evidence in the restored history branch (matching the original bounded RPC frame digest), a sealed history checkpoint and joint native/scope resumability. The original child must be reaped before a fresh child/pipe generation loads that same owned session: already-running old RPC controls cannot address the replacement pipe. The contextual continuation is a separately journaled attempt, preserving original input/proofs and immutable visit/context/session. Operation-record v2 identifies this bounded continuation history; ordinary records remain v1 and old strict readers reject the new variant. Owned multi-phase control handles retain their original fence through retirement and second probes, not merely through their first await. A valid header, unrelated branch, ambiguous acceptance or history inventory alone never authorizes continuation.

### 6a. Approved bounded subscription smoke

Use a distinct `pi-rpc-1.6.1-codex-oauth-low-v1` profile, requiring `openai-codex`, no tools, `--thinking low`, an exact state check and a 512-token model override. The profile name is already covered by immutable launch digests; do not change baseline profile or durable schema meanings. The explicit credential provider reads only the approved local source, privately extracts the selected provider's access credential and expiry, and never returns/copies a refresh grant or changes the source login. Traverse the source parent descriptor-relatively with no-follow directory opens, then open the final file relative to the retained parent. An ancestor replacement must not redirect the read between path validation and file opening; canonicalization followed by a full-path open is insufficient. A redacted `ADM_PI_OAUTH` credential value is an internal materialization carrier, removed before child environment construction. Private 0600 native OAuth storage contains only the selected access lease with an empty refresh field; no secrets or secret digests enter the journal. Require at least 15 minutes validity for a maximum five-minute smoke and Pi's five-minute proactive-refresh window; otherwise fail closed. Expiry is not permission to refresh/login/fallback. This is bounded subscription testing, not unattended refresh support.

Only this profile permits the generated access-only auth file and exact selected-model output override. Pinned Pi initializes `models-store.json` even offline; permit only this precise private, no-follow, single-link native artifact with exact empty `{}` contents, never populated catalogs/endpoints. Existing baseline layouts without it stay valid; no resource is repaired or silently adopted. Credential files are sensitive ephemeral material, not immutable skill/history evidence. Readiness/lease replacement is explicit at admission, with secure no-follow owned files; history identity/seals remain unchanged. Historical inspection does not require a credential to remain unexpired. Host shutdown, after owned jobs are closed, scrubs ephemeral auth without deleting unresolved operation/history evidence; serialized admission writes cannot overtake a newer lease.

Use the explicitly approved local Docker daemon and pinned existing image with no pulls, privileged mode, repository or daemon-socket mounts. The Rust embedding and Pi run together inside that disposable container. Only a compiled smoke executable, an access-only lease and an identity marker are copied in; private evidence uses a disposable named volume. No host bind mount or source repository is exposed. The launcher removes its owned container/volume and temporary lease exports even on failure. Scope admission is single-use and generation-bound to the full container ID. The no-tools/no-extensions/retry-disabled profile limits managed external work; independently inspect the container's process inventory, treat unexpected descendants as active/unknown, and pair any scope proof with native terminal/idle evidence. Docker attachment exit alone is not container settlement. Always stop/remove owned containers and scrub credentials; preserve uncertainty if remote/native or scope settlement cannot be demonstrated. Default offline tests never contact Docker or a model. At most three short model admissions, no automatic retries or model fallback; the lowest-cost compatible bundled model is a candidate until actual account access is verified.

### 7. Real commands preserve facts, not synthetic exits

Use the same operation service, journal, scope and explicit cwd/environment. Resolve the declared `argv[0]` against only the explicit cwd/PATH and compare the actual selected file with the approved executable identity. Preserve PATH entry order; relative and empty entries explicitly supplied in PATH resolve against the bound cwd, never the host process cwd. They cannot be silently skipped to select a later approved binary. Preserve literal child `argv[0]` separately in `SpawnSpec` while spawning the pinned resolved file with the remaining arguments; never add `sh -c`, split strings, interpolate or retry invocation. Scope spawn failures are typed: only explicit `NeverLaunched` may produce launch-error evidence; arbitrary errors remain uncertain. Scope proof of never-admitted work is valid for definitive launch failure, not for post-launch termination. Stop intent shares the original admission fence across the spawn/metadata window, followed only by bounded same-generation observation, not cancellation or invocation replay. If a workflow wants a shell it must name it. Record executable resolution and immutable arguments before admission. Pass only the explicit command environment and authority selected by the embedding caller.

Represent termination explicitly, keeping legacy numeric/launch-error records readable. Proposed new `Completion` variant represents an attributable post-launch signal termination; extend pure outcome normalization so it maps to `exited_nonzero`. Keep legacy `Command { exit: Some(code) }` and `Command { exit: None }` meanings unchanged. Do not synthesize `128 + signal`, overload `None`, or turn native harness failure into a command outcome.

Serialize stop and native exit evidence in the operation service. A normal completion already authoritatively recorded before cancellation remains a completion. ADM-induced termination before such completion produces journaled interruption/quiescence and resumability facts, not an automatic nonzero route. A terminated command cannot resume from a process beginning: report reconciliation required without launching again. The runtime handler may proceed only once the runner accepts quiescence for the abandoned normal operation.

### 8. Human gateway wraps durable runner state

Provide a library `HumanGateway` over the existing `Handle`: pending-question snapshots include committed revision, run, question, visit, labels and configured choices; submission uses `Control::Choice` and returns only its committed result. Use existing question history for already-answered diagnostics, or reject duplicates/stale input; do not create another answer database or promise that queueing is acceptance.

A disconnected/absent consumer leaves the question pending. A permission request or arbitrary model question is not a workflow human node; deny/surface it using launch policy. No terminal picker, TUI or `adm run` is added. Human waiting/timer accounting remains the runner's existing policy.

### 9. Conformance and support admission

Add Rust executable protocol fixtures that behave like Pi but need no Pi installation, model, network or credentials. They exercise accepted-but-unsettled prompts, final-message attribution, LF/CRLF/Unicode boundaries, queued follow-ups, delayed abort, out-of-order replies, oversized/malformed streams, crash gaps, stop-inspector cancellation and storage failure. Real harmless child commands test literal argv, environment/cwd, numeric exits, attributable signals where supported, no retry, bounded output and the injected scope contract. Host-dependent tests must report explicit coverage gaps rather than silently count skipped tests as proof of a supported profile.

For each advertised profile retain fixture provenance and an explicit opt-in live smoke procedure/report (version, model route, nonsecret policy, isolated skills, session binding and actual stop evidence). A live smoke is not the sole conformance test. No default test installs software, signs in, spends API credits, invokes Beads, or modifies Git. Cross-profile capability distinctions remain visible in the support inventory.

Map all 65 delta scenarios to executable tests when implemented. Use a change-specific coverage document/test with a unique active-or-dated-archive resolver; do not repoint the archived runner's existing 55-scenario checks at future main specs. Re-run its six-boundary integrated trace test and critical stop/repeated-pause recovery regressions unchanged in intent.

## Risks / Trade-offs

- [First delivery is Pi-only and requires an embedding scope provider] → Keep all ten targets and subsequent batches explicit; fail closed rather than advertise unimplemented or weakly managed support. This boundary is a review decision, not a claim that all ten are done.
- [Protocol documentation and product names change rapidly] → Record exact tested package/binary/protocol versions, source/fixture provenance and compatibility failures; no auto-update in managed sessions.
- [Two durable stores have an admission/receipt gap] → Treat ambiguous windows as unknown, preserve unacknowledged receipts, and test every boundary; no exactly-once effect claim.
- [Cancellation can leave external effects or nonresumable commands] → Preserve interruption evidence and block replay; a later ownership/recovery policy must not retroactively infer success.
- [Raw prompts/output can contain secrets] → Minimize normal diagnostics, bound private retention, keep credential values out of argv/profile records, and require explicit access to sensitive evidence rather than promising perfect redaction of arbitrary model text.
- [Strict skill/config isolation differs from an ordinary personal Pi session] → Document disabled ambient resources and require every authority/resource explicitly; inventory isolation is not a sandbox.
- [Output pressure or a stalled inspector delays stop] → Independent owned service, reserved control capacity, bounded queues/deadlines and regression probes; uncertainty is preferable to false suspension.
- [A model emits an invalid outcome envelope] → Block with attributable evidence and diagnostic; never auto-reprompt or guess a business route.

## Migration Plan

1. Keep factory schema and frozen-factory meaning unchanged. Add live modules and request metadata behind explicit construction; do not enable them by installation or validation.
2. Introduce run-store schema **v2** for the new termination representation. Keep strict read-only inspection of complete v1 and v2 stores. Keep `FrozenRun`'s existing version if its representation is unchanged. New writable stores use v2; opening a v1 store for new execution requires an explicit migration call under its exclusive writer lock.
3. Perform the v1-to-v2 upgrade atomically: validate first, preserve frozen bytes, histories, counters, runtime and question/session facts, update only the documented format metadata/representation, then commit `user_version`. Failures leave a complete v1 or v2 store, never a partly upgraded run. No automatic live dispatch follows migration.
4. Register the independently versioned adapter journal only for explicitly prepared live runs. Existing fake runs do not acquire invented native evidence; switching unfinished fake work to live work is refused. Missing expected journals on reopen fail closed.
5. Older software must reject v2 cleanly. Do not silently downgrade signal evidence; rollback uses a retained pre-migration state copy only when no later effects/progress can be discarded. Otherwise require the compatible new reader and an operator recovery plan.
6. Complete deterministic conformance, legacy-format, failure-injection and archive-safe coverage gates, then run separately authorized profile smoke checks. Present verification before archive. Main-spec sync, archive and Git publication remain later authorized workflow actions.

No material design decision is deferred to an open-question placeholder. Exact helper/type names, diagnostic wording and nonsemantic fixture organization may change without altering these contracts; changes to batching, outcome framing, required scope evidence or compatibility policy require plan review.
