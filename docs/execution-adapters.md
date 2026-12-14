# Execution adapter library

**Current status: explicit Pi library driver implemented; deployment uncertified.**
`pi::driver::PiDriver` composes durable sessions/inputs/continuations, bounded RPC
and joint lifecycle evidence. The command adapter and library human gateway are implemented.
Integrated replacement and pressure/fault coverage and offline verification pass.
The [execution-adapter change](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/openspec/changes/archive/2026-12-13-add-execution-adapters/proposal.md)
is archived; archival does not publish the code or certify deployment.
The validator remains
offline, existing execution fakes remain inert, and there is no `adm run` command.
The capability types and research inventory are not a launcher or a support claim.

## Public contract boundaries

- `adapters::contracts::LaunchBinding` records only nonsecret launch facts: project,
  environment, frozen-factory fingerprint, absolute working-directory/native identity,
  executable identity/version, adapter profile, model, tool set, authority and
  credential/environment references. Constructing/digesting it performs no I/O.
- `OperationBinding::bind` hashes the immutable dispatch and launch data. Selected
  frozen skills and their resource bytes, declared outcomes, session, context and
  lineage are included. Hashing streams canonical data rather than allocating a
  second potentially large JSON copy of captured skills.
- `OperationBinding::reattach` requires a strictly higher controller epoch and the
  same immutable payload. Epoch replacement does not create another operation or
  change the digest. It does not itself authorize, attach to, or launch a process.
- `AdapterRegistry` registers explicit concrete implementations with versioned
  `AdapterProfile` and `Capabilities`; an empty registry has no drivers. Its pure
  capability check rejects missing implementations, incompatible versions/hosts,
  missing required capabilities and absent/weak scope profiles without resolving
  credentials or launching children. This metadata check is distinct from the
  whole-workflow preparation layer described below.
- `scope::CredentialProvider` resolves an explicit reference for an explicit
  provider. `SecretEnvironment` is not serializable, redacts `Debug`, and validates
  environment syntax. A trusted launcher must clear the inherited environment before
  applying resolved values. Do not put credentials in command arguments, bindings,
  diagnostics or factory files. This wrapper does not redact arbitrary model text.

These types do not replace the runner's start/inspect/reattach/suspend port,
persist-before-dispatch rule or durable `ReceiptAck`. Nor do they provide a new
scheduler, Beads ownership, a graph-edit API or output-to-input bindings.

## Required trusted execution scope

**There is no default execution-scope provider.** The embedding host must supply
`scope::ExecutionScope` for live process-capable execution. The provider is part of
the trusted execution machinery, not untrusted model or factory content.

Its responsibilities are:

1. Advertise truthful host/profile capabilities and prepare a stable scope bound to
   the operation's immutable digest without starting operation work.
2. Launch the exact executable/argv/cwd in that scope with the explicit child
   environment, piped I/O and no inserted shell or automatic retry.
3. Preserve native instance/generation identity. A recycled PID is not the original
   process, and a saved path/session is not proof of a running operation.
4. Close **future admission**, including queued follow-ups and autonomous work,
   while retaining stop authority independently of cancelled client futures.
5. Observe and stop every descendant or backend operation the configured tools can
   create, and report unknown when that scope cannot be established.
6. Report quiescence only when all owned work is settled and no future work can
   start. Distinguish that from the ability to continue the interrupted operation.

A provider that merely kills or polls the parent PID is insufficient. The library
will not infer a portable sandbox from a working directory, tool allowlist or skill
selection. OS jobs, containers and backend-owned scopes may be provided by a
trusted embedding integration; these contracts do not install or select one.
Missing host/scope support must block live preparation, not silently enable a
weaker profile. Scope metadata is an explicit trusted declaration; final operation
results still require attributable native observations, not a declaration alone.

## Requested harness inventory

The IDs below identify research targets, not a factory-schema enum. Structural
validation continues accepting other nonempty harness identifiers without any
installed implementation or credential requirement. No target is registered by
being present in this table.

| ID | Requested family | Built-in implementation status |
| --- | --- | --- |
| pi | Pi | Implemented — explicit `PiDriver`, `pi-rpc-1.6.1-v1` and bounded OAuth-low profile; real subscription completion observed, cancellation uncertified |
| claude-code | Claude Code | Pending — follow-on batch |
| codex | Codex | Pending — follow-on batch |
| github-copilot | GitHub Copilot CLI | Pending — follow-on batch |
| opencode | OpenCode | Pending — follow-on batch |
| antigravity | Google Antigravity CLI | Pending — follow-on batch |
| grok-build | Grok Build (formerly Cursor CLI) | Pending — one family, not a separate Cursor adapter |
| kimi-code | Kimi Code | Pending — follow-on batch |
| qwen-code | Qwen Code | Pending — follow-on batch |
| deepseek-harness | DeepSeek Harness | Pending — follow-on batch |

Pi RPC is the first implemented native integration. The first delivery also includes
real literal-argv commands and a library human-question gateway; the other nine
harness implementations require later reviewed changes. Certification concerns an
actual executable/version/protocol/profile, not all releases of a product. Research
of ACP or a native SDK does not establish compatible cancellation or crash recovery.
See the [roadmap](roadmap.md) for the sequence and confirmed product boundaries.

## Concrete Pi construction and continuation

Construct `PiDriver::new` with the explicitly opened journal, conformant scope,
`ConfiguredPreparation`, host and `PiOptions`. Register its pinned
`PiRpcProfile::baseline().adapter_profile()` in `AdapterRegistry`, run
`prepare_live`, and wrap the resulting workflow in `ServicePort`. The compiling
example's `pi_registry` helper shows this. Construction performs no launch or
credential resolution. `LiveDriver::bind_prepared` is a required, nonblocking
handoff of verified journal bindings before native constructors; it has no optional
legacy path. Do not use a raw driver to bypass whole-workflow preparation.

The source-matched Pi 1.6.1 Linux baseline and explicit bounded OAuth-low variant
are implemented; the latter's constraints are described below.
Executable version labels are explicit operator approvals bound to the actual
file digest, not an installation/discovery service or certification. Protocol,
state, exact model/session identity and inventory checks run before workflow input.
All tool/environment/credential authority remains explicit; no model fallback,
automatic login, native retry or skill-script execution is introduced.

An explicit resume may load the same owned session in a **new child and pipe**
only after the old child is reaped, both native and managed-scope proofs permit
continuation, and the accepted/observed input survives in the sealed active history
branch. The new contextual instruction does not resend the frozen original prompt.
Run/operation/visit/context/lineage/session remain unchanged. The bounded journal
continuation chain retains previous inputs, stop proofs and history seals. Lost
continuation acceptance remains unknown and cannot be automatically resubmitted.
Inspection, controller replacement and administrative/cap pauses never imply resume.
A running operation whose native connection was lost cannot be recreated from a
session path: report uncertainty instead.

Defaults bound native processes to 32, retained identities to 100,000, setup/control
work to 10 seconds per phase, and observation polling to 100 ms. A process permit
is reserved before spawning and released only after reaping; unresolved/idle
processes are not evicted to manufacture capacity. Sequential task reuse closes
settled processes and reuses verified files, not unlimited cached native children.
Retain the `PiDriver` handle: after runner shutdown and `ServiceOwner::close`, await
`driver.close()` and surface its unresolved identities even if earlier cleanup
failed. Release the journal only after these owners/jobs are closed. Store lock
release still does not prove backend quiescence. No daemon is created.

The Linux test scope uses stable pidfds and a reviewed **no-fork/no-tools Rust
fixture**, with one business-input admission and explicit settlement markers. This
is not a general process scope, sandbox or certification of real Pi/bash tooling.
Real deployment needs an appropriate scope provider and separately opted-in smoke.
The [smoke procedure and current disposition](pi-profile-smoke.md) record two real
subscription-backed completions and an inconclusive cancellation attempt. Three
approved prompt admissions were used; deployment remains uncertified.

## Bounded OpenAI subscription profile

`PiRpcProfile::oauth_low()` selects `pi-rpc-1.6.1-codex-oauth-low-v1`: only
`openai-codex`, no tools, required `low` thinking and a private 512-token model
override. Startup verifies actual state before prompting. This distinct profile
name is already immutable launch data; baseline durable/profile meanings do not
change. Select it explicitly in the registry; there is no provider/model fallback.

`pi::oauth::FileAccessProvider` reads an explicitly approved private local login
reference without executing credential commands or changing that login. Every
ancestor is opened no-follow and the final source is opened relative to its retained
parent descriptor, so an ancestor swap cannot redirect the read. Symlinked ancestors
and `..` paths are refused. Only the selected access lease is returned, never refresh
tokens or other providers. Require
15 minutes validity for the five-minute smoke plus refresh margin. Insufficient
validity fails rather than triggering refresh/login. This is not unattended OAuth
refresh support. Its redacted internal carrier is removed before child environment
construction; only private 0600 native auth contains the access lease. No secret or
secret digest enters journal bindings. Baseline auth still must be empty. Pi's
native `models-store.json` artifact is accepted only with exact empty `{}` contents
and private/no-follow/single-link checks; populated caches cannot supply authority. Host close
scrubs generated auth after operation owners close, retaining history/evidence.

The explicitly opt-in `pi_subscription_smoke` example uses a pinned existing Docker
image with no pulls, privileged mode, repository or Docker-socket mounts. A compiled
Rust embedding and an access-only lease are copied into the disposable container;
a private named volume retains evidence until it is copied out and removed. No host
bind mount is required. Default execution is inert. Its scope rejects unexpected local descendants and **does not
claim provider-side cancellation from a disconnected stream**; an inconclusive stop
is not deployment certification. See the smoke record for actual findings.

## Literal command driver

`command::CommandDriver` implements the initial `literal-argv-v1` Linux profile.
Its [inert compiling example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/explicit_command_adapter.rs) registers
commands with the same explicit journal, configured preparation and conformant scope.
Use whole-workflow `prepare_live` and `ServicePort`, not a raw driver as a launcher.
A separate operator `command_execution` grant, approved executable digest, cwd
identity and environment are required. Commands do not need agent model/session/skill
capabilities and cannot masquerade as agent harnesses during preflight.

The declared vector is literal, including child `argv[0]`. Absolute/relative paths
resolve from the bound cwd; bare names require an explicitly approved `PATH`.
Search order is preserved: relative entries, including `.` and empty entries, refer
to that bound cwd, never the embedding process cwd. A relative entry is not skipped
to reach a later approved binary. Ambient PATH, shadowing a different file, cwd search
without an explicit PATH entry, string splitting, variable/wildcard expansion and
automatic shell fallback are refused.
The actual selected executable must match the pinned approved identity. Only an
explicit shell executable and its declared script introduce shell interpretation.
The scope provider must honor the exact `SpawnSpec.argv0` separately from the
resolved executable path. No captured skill script runs automatically.

`ExecutionScope::spawn` distinguishes `SpawnFailure::NeverLaunched` from
`Uncertain`; ordinary provider error strings are conservative uncertainty, never
launch-error evidence. A definitive process-creation failure becomes one mechanical
launch-error receipt only with matching closed/never-admitted or quiescent scope
proof. Unknown acceptance never authorizes another invocation. Real post-launch
numeric exits/signals remain distinct from launch failure and administrative stop.
Stdout/stderr are drained independently with 1-MiB tails by default; private output
is accessible only while retained and its Debug is redacted. Output is not parsed
as a route or typed node result. Stdin is closed; this is not an interactive UI.

A stop fences the original admission synchronously, cancels its owned child and
independently stops the managed scope. A bounded same-generation observation phase
can wait for an in-flight native metadata acknowledgement; it never replays a
command or cancellation request. Suspension needs both native and whole-scope proof.
ADM interruption persists nonresumable quiescence rather than an invented nonzero
exit; resume reports reconciliation required, including repeated attempts. The
same still-running owned command may be inspected/reattached after writer replacement
without invoking it again. Lost native identity or scope proof remains unknown.

Retain the driver and await `close()` after runner and service cleanup, surfacing
all unresolved identities. A failed resume diagnosis may leave runner shutdown
unclean even when native cleanup succeeds; shutdown does not erase reconciliation
requirements. Mechanical zero does **not** prove business correctness; interruption
neither rolls back external effects nor promises exactly-once effects.

## Library human gateway

`human::HumanGateway` wraps the existing runner `Handle`, not another scheduler or
question database. `pending()` returns committed revision/run/question/visit IDs,
node/context/lineage, prompt and declared choice IDs/labels. It exposes the runner's
last readiness/problem/phase, not an independent claim that restored native work is
reconciled. Question Debug omits private prompt/choice text. Keep the host's runner
handle alive independently of any connected frontend.

Use `PendingQuestion::answer` for an explicitly selected choice, then
`gateway.submit(Some(answer)).await`. `None` means EOF/disconnection/no selection
and submits **no control**. Success contains the committed answer revision from
`Control::Choice`; queueing or a frontend callback is not acknowledgement. Invalid
choices, wrong runs/visits, future revisions and obsolete/already-answered questions
are rejected. An older snapshot revision remains usable when the **same** question
and visit are still pending: sibling progress must not redirect an answer to a new
question. No default choice, guessed question ID or implicit approval exists.

A persisted answer during an administrative hold does not resume the run. A lost
acknowledgement/canceled submit client may leave an answer committed; inspect that
original identity rather than claim rollback or submit it to the next question.
Dropping an idle gateway or absent input leaves unanswered questions pending while
independent siblings can finish. Human-only/overlapping-work runtime accounting is
still the runner's policy; this library adds no timer or interpretation of waiting.

The [compiling embedding example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/human_gateway.rs) accepts the caller's
explicit operator selection. It supplies no full interactive frontend, native
harness permission/question UI, TUI, Beads integration or `adm run` command. Native
permission escalation remains denied/unsupported by the execution authority profile.

## Command termination representation

`Completion::Command { exit: Some(code) }` still means an actual numeric exit;
`exit: None` still means a definitive failure to launch. `CommandSignaled` preserves
an actual positive `SignalNumber` and the native core-dump flag, mapping to
`exited_nonzero` without assigning a fabricated numeric exit or launch failure.
An ADM-induced administrative interruption must be retained separately by the
future operation service rather than converted into a completion or automatic
command retry. New writable run stores use format 2; legacy format 1 remains
readable and requires explicit atomic migration before new execution. FrozenRun
itself remains version 1. See [state compatibility and adapter evidence](local-run-state.md)
for the migration, acknowledgement, retention and rollback rules.

The independently versioned adapter journal can now register a pristine live run,
bind its committed intents and launch profiles, record pre-effect admission/native
identities, and retain native/scope-proven completions until durable runner
acknowledgement. None of these storage APIs launches a harness. Missing expected
evidence is refused, not replaced. Completion queueing is not acknowledgement;
dropped/negative acknowledgements leave the receipt replayable. Cached Running or
Admitting evidence is not proof of current native activity and requires inspection.
There is no retention API that deletes unresolved or unacknowledged operations.

## Explicit whole-workflow preparation

`preflight::prepare_live` takes an owned writable store, an explicitly registered
matching adapter journal, registry, scope provider, launch map and mandatory trusted
`PreparationVerifier`. It scans **all** process-capable nodes in the selected frozen
workflow, including later fork branches and limit/runtime handlers, before invoking
any verifier callback. Human nodes need no executable binding. Unknown/extra launch
entries, unsupported versions, absent adapters and weak lifecycle profiles fail
closed. Only explicitly registered concrete Pi/command drivers become dispatchable;
the registry is never populated by installation or structural factory validation.

The verifier must check actual executable/protocol, cwd and policy identities,
authority/credential readiness and frozen resources. It must not prompt, install,
update, log in interactively or execute skill scripts. There is no permissive default
verifier. `EnvironmentVerifier` composes explicit environment/credential readiness
with the mandatory host/resource verifier. Frozen-byte materialization and the Pi
native inventory checker are available as separate preparation helpers.
Preparation returns a bounded port only after every check succeeds. Each dispatch
revalidates frozen request content and prerequisites and binds the committed runner
intent through the journal before invoking its concrete driver. Large captured-byte
comparisons/hashes run outside I/O-worker and constructor locks. Synchronous local
tickets fence delayed revalidation without making stop wait for that callback.

A retained prepared port requires `rebind_writer` with the actual replacement writer
before accepting its new epoch. This repeats whole-workflow checks, closes old
admission tickets and preserves frozen payload identity; it does not resume work.
The concrete driver remains responsible for native admission/receipt/continuation
proof and the scope provider for validation at the physical launch boundary.

### Concrete composition and compiling example

`preparation::ConfiguredPreparation` composes immutable workflow/resource binding,
explicit environment/authority resolution, and required `HostIdentityVerifier`
checks. It refuses another workflow's materialized selection. `LocalIdentityVerifier`
provides read-only filesystem checks for approved executable digests and retained
working-directory witnesses; it never runs `--version`, logs in or discovers
software. Version labels are approval facts: a concrete adapter must still perform
its version/protocol feature checks before prompting. Literal command profiles use
the native termination interface and need not pretend different programs have one
shared harness-binary version.

The built-in directory witness currently requires Unix plus filesystem **birth-time**
metadata. A held descriptor prevents current inode reuse, and the birth-time stamp
distinguishes replacement across downtime; ordinary repository edits do not alter
that identity. Unsupported hosts/filesystems require a conformant host verifier,
not a weaker path-only fallback. Executable hashing is bounded (default 128 MiB),
read-only and outside I/O-worker locks. Explicit final aliases are preserved (for
example `cargo` dispatching through `rustup`) rather than changing argv-zero basename
semantics by canonicalizing the alias away. The scope provider remains responsible
for validating identities at physical launch, not merely trusting earlier preflight.

The [compiling library example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/explicit_live_preparation.rs) takes
operator-supplied registry construction, authority/environment preparation, host
identity approvals, journal and scope. It materializes captured resources, binds
that context, preflights the whole graph, then wraps the result in the owned service.
Its `main` does nothing; it is not a production launcher or another scheduler.
Creating/reopening a journal remains explicit: create only for pristine live use,
reopen expected evidence on recovery, and never replace a missing expected journal.
Use absolute state-root paths consistently. Setup failure does not imply that a
previous backend is quiescent; retain evidence and report/stop it through its owner.

Factory loading/CLI validation and `RunStore::inspect` do not call these APIs. Tests
keep live launch maps, registered drivers, identity/scope providers and credential
references present while exercising those offline paths, and assert no executable
probes, provider/network callbacks, adapter journals or prepared resources appear.

## Explicit authority and environment resolution

`authority::AuthorityProfile` approves specific executable digests, directory
identities, tools, model routes, credential/environment references and scope profile.
Commands require a separate explicit grant; anonymous model routes must be explicitly
listed. A content-addressed `authority:sha256:...` reference binds **all** approval
fields, not merely a reusable display name. Skills, repository instructions and
native permission questions are not authority inputs. This API is not an OS sandbox
or a substitute for the required scope provider and native tool restrictions.

`environment::EnvironmentPreparation` resolves only operator-selected references
through `EnvironmentProvider` and `CredentialProvider`. No process environment is
inherited by this resolver and there is no login/install/update path. Callers apply
the returned `SecretEnvironment` only after clearing the child's inherited
environment. Resolved values are redacted in `Debug`, absent from launch/policy
serialization and never converted to argv. Environment credentials remain in memory;
the explicitly selected OAuth profile instead writes only its short-lived access
lease to private native auth storage, then scrubs it at host close. Arbitrary provider error
text is discarded from normal diagnostics. Reference names themselves must be
nonsecret; this is not a sanitizer for secrets incorrectly put into configuration.

Only approved environment/credential keys are accepted. Executable/configuration
hooks such as `NODE_OPTIONS`, loader injection and caller-supplied `PI_*`/`MCP_*`
settings are rejected, including case variants; native managed settings are inserted
by the adapter. Duplicate/case-colliding/shadowing keys fail rather than overriding
credentials silently. Defaults limit the combined environment to 128 variables,
256 KiB, and one 10-second readiness deadline. Missing/empty/failed credentials block
preparation; explicitly anonymous routes do not imply a fallback login. Resolution
is repeated at admission, so stale readiness does not retain old credential values.

## Frozen skills and native inventory

`skills::materialize_workflow` computes the union selected by agent nodes in the
chosen frozen workflow, not all skills in the factory. Pass the **private run
directory** (`store.directory()`), not an arbitrary nonprivate state root. It creates
`adapter-resources-v1`, hashed bundle directories and a bounded manifest, entirely
from captured bytes. `selection` returns only an individual agent's explicit paths;
no ambient directory scan or source reload occurs, including empty selection.

The current secure writer uses pinned Rustix 1.1.6 descriptor-relative Unix APIs.
Directory components and files use no-follow opens; files are exclusive/private,
regular, single-link and non-executable. Directories are private/traversable. Binary
resources and literal Unix backslashes are preserved, not normalized into nested
paths. Invalid/traversing/absolute paths, collisions, unsupported encodings and
Windows-unrepresentable names fail explicitly. There is **no non-Unix secure writer
yet**: unsupported hosts fail instead of using a weaker portable fallback. This
resource helper is not a portable isolation engine or execution-scope provider.

Defaults bound file bytes to 64 MiB, files to 10,000, total file/directory entries to
20,000, path metadata to 4 MiB, bundles to 128, absolute paths to 4096 bytes, manifest
to 1 MiB and depth to at most 128. Directory/path expansion consumes bounds even for
empty files. Existing resources are reused only after strict manifest, inventory,
identity and byte verification; incomplete, changed, extra, executable, hardlinked
or symlink-replaced evidence is refused rather than repaired or overwritten.
Private modes/fingerprints do not defend against a trusted owner rewriting all
state; scope/authority enforcement remains a separate integration responsibility.
No captured script runs during preparation and v1 supplies no execute bits to infer.

`pi::inventory::verify_native_inventory` checks the prepared files, sends correlated
`get_commands` **before any workflow prompt**, rejects missing/unexpected/duplicate/
shadowed skills and all extension/template commands, and checks files again. Every
expected name must point to its exact captured `SKILL.md` with explicit CLI,
temporary, top-level provenance; user/project/package origins are not filtered out
silently. Its result is tied to the native scope reference and selection digest,
not a workflow outcome or quiescence proof. The [1.6.1 fixture provenance](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/tests/fixtures/pi/1.6.1/README.md)
records inspected source hashes. These helpers alone are not a dispatchable or
certified deployment; the concrete driver composes them as described below.

`pi::profile::PiRpcProfile` pins the initial `pi-rpc-1.6.1-v1` contract and currently
lists Linux as its conformance-fixture host. Unknown versions or missing declared
settlement/resource/control features are refused. The version parser consumes the
bounded output of an explicitly scoped probe; it does not secretly launch Pi.
Setup then probes actual idle/session/model state, cancellation/retry/queue controls
and native inventory without sending a workflow prompt. Fuzzy/wrong models, foreign
sessions, active or queued work, missing controls/resources and ignored compaction
controls fail closed. Pi has no universal capability RPC: the pinned source/version
declaration establishes the `agent_settled` contract, while actual event conformance
and deployment certification remain separate. Version text alone is not certification.

The profile generates explicit resource/trust/tool/session flags and a private
environment, never credentials or prompts in argv. Managed settings also disable
idle **cache warming** (enabled by default in 1.6.1), provider/agent retry and automatic
compaction. The driver exclusively prepares/verifies those settings before startup
and still requires settlement plus scope proof after work. Nothing registers or
launches a driver automatically.

`pi::turn` adds an owned initial-input submitter and event pump, not a second graph
scheduler. Literal frozen instructions, proposal/task snapshot (including an explicit
absent task for proposal-scoped nodes), stable session/lineage and the declared-outcome
contract are framed within a bounded private prompt. The RPC ID/frame is reserved
first, then native identity and input admission are persisted before any frame write.
Newly learned native facts may fill missing fields but cannot replace known identities.
A single-use reservation plus an irreversible `InputGate` prevents a queued prompt
from running **after** priority abort/queue controls have overtaken it.

The subscribed pump binds scope, native request reference and payload digest before
submission. It ignores streamed deltas and cached pre-input assistant messages,
tracks retries, compaction and bounded active tool IDs, and waits for a correlated
`started`/`queued` acknowledgement plus attributable terminal events. `handled`,
rejection, generic acceptance and lower-level `agent_end` never supply a business
result. Registration failure, including lost metadata acknowledgements, never writes
the reserved frame; ambiguous acceptance is retained without replay. Ordinary client
cancellation leaves the independently owned protocol tasks running. Closing their
owner is not a scope/pause proof. `PiDriver` owns these tasks and RPC peers outside
ordinary client futures; wrap the prepared port in `ServicePort`.

`pi::result::OutcomeCandidate` validates the authoritative final assistant's exact
one-object contract, bounded to 64 KiB. It rejects duplicate/unknown keys, multiple,
partial, fenced or prose results, wrong version/run/operation/visit, undeclared
outcomes, non-final/tool content and unsuccessful stop reasons. Native parser errors
are not echoed into normal diagnostics. Thinking and streamed deltas are not final
text. Envelope validation may happen before settlement, but cannot produce a receipt
proof until the **same** authoritative message remains terminal after native
settlement and the original scope supplies matching positive quiescence evidence.
A later automatic turn or replacement message invalidates an earlier candidate,
even if its text is identical. These validators still do not construct/register a
live driver or infer anything from a surviving session file.

`pi::sessions` now reserves native session plans in the journal **before** private
file creation or native admission. Safe opaque IDs encode the committed run/ADM
session, never task text as paths. Plans retain the exact proposal/task/agent/policy/
lineage and launch digest. Per-session indexed journal leases serialize reuse: a
later visit needs the same committed task-local binding, the previous operation's
durable completion/quiescence and a sealed history checkpoint. Fresh visits never
borrow that conversation; an interrupted visit keeps its original plan and locator.

Each plan owns `pi-sessions-v1/<digest>/` under the private run directory, with
separate agent/home/session directories (0700), non-executable single-link files
(0600), a content-checked owner manifest, isolated managed settings and empty auth
storage. A v3 header is exclusively created at `sessions/session.jsonl` before Pi
starts; this avoids native lazy file creation and fixes the exact native ID/path.
SQLite supplies its UTC creation timestamp; this is not workflow runtime accounting.
The Unix descriptor-relative backend requires filesystem birth-time identity proof;
other hosts fail explicitly, rather than weakening replacement detection.

History inspection bounds total bytes (64 MiB), record bytes (1 MiB), entries
(100,000) and retained ID bytes (4 MiB). It validates the owned v3 header, strict
JSONL, unique IDs/known parents and generation witnesses. Checkpoints seal exact
bytes only after independent native/scope quiescence. Before sequential reuse, the
idle file must still match that complete checkpoint; during an operation the prior
sealed prefix must remain unchanged. Copies, hardlinks, symlinks, public/executable
files, malformed/truncated records, altered configuration and incomplete/orphaned
preparations are refused without repair. Lost metadata acknowledgements require
inspection; no possibly admitted workflow input is repeated.

A valid history, even with a successful assistant/outcome in it, proves neither
completion nor present activity nor permission to resend. Writer replacement may
verify the same binding without reactivating it. The session tests combine the
existing inert executor with real private files and synthetic terminal/scope facts;
they do not certify a live deployment. Concrete driver tests additionally launch
the std-only RPC fixture through the explicit pidfd-backed no-fork test scope.

`pi::control::PiNativeControl` retains the actual scoped RPC peer and original
binding independently of inspection clients. Cancellation closes its irreversible
input gate synchronously, then attempts queue clearing, retry abort and active
abort independently. The final idle probe shares reserved stop capacity; ordinary
`get_state` inspectors use the ordinary lane, so exhausting that lane cannot starve
cancellation. Delayed/unsupported controls and deadlines never become positive
pause proof. An attributable child wait result supplies only the native half;
active or uncertain managed descendants still prevent suspension. Idle without a
correlated declared result does not automatically reprompt or imply completion.
Pi idle is continuable only after the original child is reaped, the known
accepted/observed input's exact RPC-frame digest is found in the restored history
branch, and the independent scope also proves resumability. Header-only, unrelated
branch, ambiguous or unowned history is insufficient. A sealed checkpoint precedes
the new continuation admission; missing evidence is refused, never repaired.

Native control pairs with `ScopeCoordinator`, which now serializes a complete
native+scope terminal pair against stop/suspension. A stop that wins first rejects
a late completion inspector. A terminal pair confirmed first remains retained
through journal failure/lost acknowledgements, so later cancellation cannot erase
it or invent an interruption outcome. All scope stopping is still attempted
independently of persistence failure. Late valid assistant text after cancellation
cannot change a suspended visit into completion, and repeated writer inspection
neither opens input nor clears effective pause authority. These components are
credential-free-tested components; the concrete `PiDriver` now assembles them.
It is not a production scope provider or deployment certification.

### Epoch- and generation-bound controls

`ExecutionPort::inspect` and `suspend` now take `ExecutionControl { key, epoch }`
and return an owned `ControlFuture`, not a self-borrowing key-only operation.
`DispatchRequest::control()` creates the ownership request. This is a direct Rust
API replacement for this unreleased WIP: callers and fakes use the same contract,
with no key-only forwarding path. Durable store compatibility is unchanged.

The runner constructs controls **before** task queueing. The service synchronously
binds the concrete backend future under its ownership lock, then checks epoch and
service generation again before polling it. Stale epochs fail before backend
construction; deferred controls cannot follow later admission. A reattachment
constructed before a subsequent stop cannot reopen that stop's barrier merely by
being polled later. The prepared router rejects stale/foreign ownership before
closing a gate or calling a driver; `rebind_writer` is still not permission to resume.

`ScopeCoordinator` also captures the original admission-fence identity and native
scope synchronously. Journal reads cannot replace that target with a newer attempt.
Fresh native generations require fresh tickets; old futures keep the original,
irreversible fence. Ownership/generation checks precede native/scope callbacks and
terminal-cache mutation, not just persistence. Drivers must restore verified retained
generation authority before exposing native controls; an unbound lookup is refused.
`NativeControl` constructors must bind their supplied record, never look up a newer
attempt by key after deferral.

The adversarial [affinity tests](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/tests/adapter_control_affinity.rs) exercise owned
service-to-scope handoff, same-epoch generation replacement, and writer replacement,
asserting **no callbacks** before stale rejection and no closure of the replacement's
ticket. Their replacement scopes are synthetic metadata, not a launched model or
certification of Pi continuation. Concrete [driver tests](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/tests/pi_driver.rs)
also exercise real fixture children, single-slot sequential task reuse, a replaced
paused controller, explicit continuation in the same visit/session and a delayed
old control while the replacement child is active.

## Owned service and bounded transport

`service::ServicePort::spawn` wraps a **conformant** execution port and returns its
client plus a `ServiceOwner`. Backend jobs and receipt relays remain owned when a
client future disappears. Stop calls have reserved capacity; a full controller
completion channel does not hold the stop path or acknowledge a receipt. Admission
is rechecked under the ownership lock when constructing a backend future. Port
constructors must be nonblocking/non-reentrant and capture their live admission
ticket synchronously, before returning the future. This closes the check-versus-
construction race; an async body must retain that ticket across all metadata awaits.

`transport::RpcPeer::attach` consumes an **already scoped, piped** child. It never
spawns or discovers an executable. It correlates transport-owned IDs, accepts LF or
CRLF records and literal Unicode separators within JSON strings, and rejects
malformed, duplicate-key, oversized, truncated and unmatched records. Stdout and
stderr are drained independently, including after a protocol failure. The writer
serializes frames; reserved controls cannot interrupt a partially written frame.
The independent scope stop path must remain available in that situation.

Current implementation defaults (embedding choices, not product guarantees):

| Bound | Default |
| --- | --- |
| Service active operations / session registrations | 32 / 128 |
| Service ordinary calls / reserved stop calls | 128 / 33 |
| Service receipt relays / retained identities | 128 / 100,000 |
| Service shutdown grace | 30 seconds |
| RPC record / stderr diagnostic tail | 1 MiB / 1 MiB |
| RPC events / ordinary requests / reserved controls | 128 / 32 / 8 |
| RPC request deadline / transport close grace | 10 / 10 seconds |
| Outbound JSON nesting depth | 128 |
| Agent connection retries / total setup deadline | at most 2 / 10 seconds |
| Connection backoff / maximum backoff | 100 / 500 milliseconds |
| Prior proven-unstarted admission attempts | at most 32 |

Resource/deadline settings reject zero, invalid or unrepresentable values. Session
registration is conservative: exhaustion blocks admission, not silent eviction of
an idle/unknown backend. Scope metadata caches use the explicit retained-record
budget, not the live-process budget. Reaped Pi pipes/native slots are released after
durable joint quiescence (including noncontinuable interruption); their evidence is
not evicted. Thus an abandoned ordinary visit cannot consume a runtime handler's
only live slot. A validated historical native stop proof may survive pipe release,
but still requires independent matching scope evidence and never authorizes replay.

Outbound serialization stops at the byte bound instead of allocating a complete
second oversized frame. Event/pending/diagnostic queues are finite. Saturation,
EOF or protocol failure closes the transport; a written request or an in-flight
deadline is **uncertain**, never successful acceptance or a launch failure. A
`BeforeWrite` error concerns that frame only: it is not proof that the operation
never started. Request deadlines remain owned after a caller drops its future.

Diagnostics are bounded and use static safe failure categories. Diagnostic-tail
`Debug` is redacted and its digest can identify retained bytes. Explicit raw tail
access remains sensitive: stderr, native JSON and model text may contain secrets;
these types do not sanitize arbitrary child output. Do not put raw tails, prompts
or credentials in normal logs. No credential value is written by the transport.

`recovery::connect_agent` is an agent **connection** helper, not another scheduler.
It preserves the original immutable operation binding and uses one total deadline.
Only trusted, positively pre-admission transient connection failures permit bounded
backoff; permanent failures, ambiguous acceptance, in-flight cancellation and
timeout do not. Stop preempts backoff. Commands are rejected before any callback.
The callback must not submit the workflow prompt or fabricate pre-admission proof;
this helper never authorizes prompt replay, another visit or a command retry and
never resets runner allowances or elapsed time.

## Joint scope lifecycle

`lifecycle::ScopeCoordinator` requires an embedding `ExecutionScope` and independent
`NativeControl`. A capability declaration, idle turn, final text or parent exit is
insufficient on its own. Native operation/session/process generation and scope
references must match the immutable binding. Active descendants or queued/autonomous
work keep evidence Running even after native final output; absent/conflicting proof
remains Unknown. A native completed result becomes a receipt only with attributable
terminal facts and matching whole-scope quiescence.

Native constructors reserve an `AdmissionFence` synchronously. They check it after
metadata awaits and atomically `enter` it exactly once after durable admission and
before scoped spawning. Stopping permanently closes old tickets, including deferred
starts. A fresh authorized start of a proven-unstarted intent gets another ticket,
not a reopening of an old future's permission. The provider must also fence future
admission at its native scope boundary; the local ticket is not a sandbox.

Stop attempts native cancellation, scope admission closure and scope stopping
independently; a stalled inspector does not stand in front of them. Known original
scope authority is retained outside the controller future so stopping is still
attempted when journal writes fail. Failure to durably record the resulting proof
remains an error. Scope providers must validate generation before targeting an
instance; PID reuse must never cause an unrelated process to be killed.

Positive scope/native idle proof persists `Quiescent { continuable }`. Continuation
requires **both** sides to establish resumability; quiescence alone cannot authorize
replaying a terminated command or restarting unknown agent work. Historical proof
survives controller epoch replacement without implicitly reopening admission.
Per-operation journal revisions reject older inspection snapshots replacing newer
stop authority. Explicit continuation remains part of native integration, not a
side effect of inspecting or claiming an epoch.

`NeverAdmitted` is stronger than idle: it proves no operation work was admitted and
future admission is closed. Paired with attributable native NeverStarted evidence,
it persists `ProvenUnstarted`. A later authorized admission retains the old proof,
requires a new scope generation and preserves the same operation/visit/context.
An ambiguous Admitting marker, missing row/journal, lost process, or empty session
file does not supply this proof and must not trigger a blind retry.

## Shutdown and local release

Request runner shutdown, await its actor, explicitly close the owned service and
inspect `ShutdownReport.uncertain`, **and** await `RunStore::closed()`'s observer.
Attempt backend cleanup even if the runner or storage failed; do not return early
before making that attempt. An empty uncertainty list reports the wrapped port's
quiescence evidence, not independent certification that its implementation is
truthful. A nonempty list must be surfaced with operation identities and retained
evidence, not converted into a successful pause.

The runner-store observer proves worker/OS-lock release **only**, not backend
quiescence. RPC close reports native process/transport facts, not scope-wide
quiescence. Dropping `ServiceOwner` schedules best-effort shutdown only when a Tokio
runtime remains; awaiting `close` is the supported explicit shutdown path. Releasing
local locks, dropping a child/client, or aborting a future is never a stop proof.
The compiled [service module example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/src/adapters/service.rs) gathers runner,
backend and local-release results separately, including failure paths. Release
remaining native clients and journal owners after unresolved work is reported.
Native-driver host cleanup is broader than an old controller call: it still closes
and stops each exact retained scope when a newer verified writer epoch has fenced
controller controls. Commands mark interruption before any physical stop. Removed
Pi pipes do not erase unresolved scope records on repeated cleanup. Such fallback
cleanup does not invent a durable pause or completion; uncertainty remains visible.

## Deterministic conformance and scenario coverage

The [adapter scenario map](adapter-scenario-coverage.md) assigns all 65 delta
scenarios to executable tests, independently of the archived runner's 55-scenario
map. Its resolver rejects missing/ambiguous active/archive sources; duplicate,
foreign or non-executable mappings fail rather than quietly dropping coverage.

```sh
cargo test --test adapter_contracts --test adapter_profiles --test command_termination --test adapter_documentation
cargo test --test store_migration --test adapter_journal --test adapter_ledger --test adapter_receipts
cargo test --test adapter_service --test adapter_transport --test adapter_recovery --test adapter_lifecycle --test adapter_control_affinity
cargo test --test adapter_preflight --test adapter_environment --test adapter_skills --test pi_inventory
cargo test --test adapter_preparation --test adapter_inert
cargo test --test pi_profile --test pi_turn --test pi_result --test pi_sessions --test pi_control --test pi_driver
cargo test --test command_driver
cargo test --test adapter_integration --test adapter_fault_matrix --test adapter_pressure --test adapter_coverage
cargo check --example explicit_command_adapter
cargo test --test human_gateway
cargo check --example human_gateway
cargo check --example explicit_live_preparation
cargo test --doc
```

These tests need neither a harness installation nor credentials and do not prompt a
model. Transport tests compile a std-only Rust [executable fixture](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/tests/fixtures/protocol/README.md)
with cleared child environment. Lifecycle fixtures deterministically model native
and scope observations; they do not certify a production provider's descendant or
host-isolation machinery. A future live smoke check requires explicit opt-in and a real deployment
scope provider. Deterministic tests are not conformance certification of a live Pi
deployment. The separately authorized subscription experiment observed normal
completion, but provider-side cancellation is still unproven. Integrated traces compare two explicit tasks, parallel native/command
work, reusable sessions, partial joins, human input, route counters and spent runtime
at six replacement boundaries. Crash-tail uncertainty is asserted separately, not
silently equated with an uninterrupted run. Temporary paths/process instances are
not cross-run identities: original frame digests, logical IDs/session maps and graph
history are compared, while native instances/bindings are checked within each run.
The cross-store matrix covers all 27 before/during/lost-ack combinations of native
completion, runner receipt and journal acknowledgement. Pressure checks include
single-slot handlers, 16 sequential reusable visits, a mixed fork and host closure.
