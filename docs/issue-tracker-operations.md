# Explicit issue-tracker operations

## Implementation status

Implemented in `add-issue-tracker-integrations`: typed data-only contracts,
offline version-2 named connections and inert issue declarations, explicit wire
versions, durable journals, direct Rust provider dispatch, explicit proposal/task
bindings, bounded request files, and visit-attributed result publication.
**All six providers—Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues, and
Gitea Issues—pass the same fake-transport basic lifecycle suite.** Integrated
runner tests cover named scopes, every outcome, redaction, and recovery. Native
feature differences and unsupported combinations remain explicit; installed-tool
and live-service compatibility are not established. The CLI still exposes only
offline factory validation; there is no `adm run` or `adm issue` command.

See [provider support](issue-provider-support.md), the complete
[scenario inventory](issue-scenario-coverage.md), and
[verification/evidence boundaries](issue-verification.md). Passing contract tags
alone is not adapter conformance or production permission/topology evidence.

## Workflow boundary

Issue operations are first-class declarations in the workflow graph. The
Rust/Tokio runner, not definition Python, invokes an explicitly supplied issue
integration. They are not generated shell commands, ordinary command nodes, nested
ADM invocations, or agent instructions. Graph routes determine what happens after
structured outcomes. No issue lifecycle is inferred from role names or terminal
success.

Agent-side tracker access is separate: the user configures their harness's tools,
MCP servers, permissions, and authentication. An ADM tracker connection does not
install those tools, inject credentials, or guarantee the agent can use a tracker.
Agent-side tool actions are not automatically attributable ADM issue receipts.

## Declaration API

Requires `schema_version = 2` in `.adm/project.toml`:

```python
from adm import issue

issue(id, tracker, operation, target=None, arguments=None,
      request_file=None, result_file=None, context="proposal")
```

- `id`: nonempty graph node ID, unique within its workflow.
- `tracker`: explicit configured connection name, not a default or failover chain.
- `operation`: one of the operation names below.
- `target`: either a qualified literal issue reference or exactly
  `{"context":"proposal"}` / `{"context":"task"}`. The task selector requires
  `context="task"`. No issue identity is inferred from agent text or opaque IDs.
- `arguments`: one operation-specific inert dictionary; omission means `{}`.
- `request_file`: alternative runtime JSON argument source, mutually exclusive
  with `arguments`. Its contents need not exist during validation.
- `result_file`: optional repository result projection. It must include `{visit}`;
  only `{run}`, `{token}`, and `{visit}` substitutions are permitted.
- `context`: `proposal` by default or explicit `task`, just like other executable
  nodes. It does not acquire ownership or select work.

All applicable outcome routes are required, even if one provider rarely returns a
particular outcome. Only `list`, `comments_list`, and `relations_list` add `empty`.
The [complete example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/issue-workflow/README.md) validates offline:

```sh
cargo run -- factory validate --project examples/issue-workflow
```

### Named connection settings

Connections live under `[issue_trackers.<name>]` in the version-2 manifest. Names
start with an ASCII letter or underscore and contain letters, digits, underscores,
or hyphens. Every connection has a strict `provider` tag:

| Provider | Required settings | Optional settings |
| --- | --- | --- |
| `backlog_md` | `root` (project-relative tracker project directory) | `executable` |
| `beads` | `root` (project-relative tracker project directory) | `executable` |
| `github` | `api_base`, `repository` (`owner/name`), `credential_env` | none |
| `linear` | `api_base`, native team UUID `team`, `authentication` (`api_key` or `bearer`), `credential_env` | none |
| `gitlab` | `api_base`, `project` (positive numeric ID string or namespaced path), `credential_env` | none |
| `gitea` | `api_base`, `repository` (`owner/name`), `credential_env` | none |

`api_base` is an absolute HTTPS API URL without userinfo, query, or fragment. There
are no implicit API-base defaults. `credential_env` names an environment variable;
it is not a place to paste the token. Loading does not look up that variable.
Inline token/header fields are rejected. Local roots cannot be absolute or contain
parent traversal; actual no-symlink containment is a runtime precondition. Offline
validation does not require those directories or programs to exist.

### Input shapes

Literal targets use the `IssueRef` shape. For example, a qualified GitHub number is:

```json
{"connection":"primary","provider":"github","scope":{"kind":"repository","owner":"example","repository":"project"},"native":{"kind":"number","number":12,"api_id":null}}
```

A literal target must match its node's connection provider/scope. Number-based
providers use `number` separately from optional `api_id`; local providers use a
`local` native ID, and Linear uses a `linear` native ID with an API `id` and optional
human-readable `identifier`. No target is permitted for capabilities, metadata,
list, or create. Other operations require one, unless it is deferred to a declared
runtime request file.

| Operation | Inline `arguments` shape |
| --- | --- |
| `capabilities`, `get` | `{}` |
| `metadata` | `categories`: nonempty unique list of `statuses`, `labels`, `assignees`, `fields`, `relationships`; optional `page` |
| `list` | Optional `text`, `statuses`, `labels`, `assignees`, qualified `parent`, and `page` |
| `create` | Required nonblank `title`; optional `description`, native `status`, `labels`, `assignees`, `provider_fields` |
| `update` | Nonempty patch: optional `title`, description change, label/assignee collection changes, `provider_fields` |
| `transition` | Required `status` with native `id` and/or `name` |
| `comments_list`, `relations_list` | Optional `size` and `continuation` (page request fields) |
| `comment_add` | Required nonblank `body` string |
| `relation_add` | Required `kind` (`blocked_by`, `related`, `child_of`) and qualified `other` reference |
| `relation_remove` | Required native `relation_id` |

Native status objects have optional `id` and `name` but require at least one
nonblank value. A page request defaults to `size=100`; size must be 1..100. An
optional continuation contains `opaque` and `query_fingerprint` so later adapters
can enforce query/connection scoping. Provider-specific field/filter availability
is not inferred from structural schema validity.

A string remains literal text, including apparent interpolation syntax. Objects
such as `{"from_node":"review","path":"summary"}` cannot stand in for a comment
body. There are no general cross-node expressions or Python execution at dispatch.

The runtime request-file envelope is versioned separately from a frozen node:
`{"schema_version":1,"arguments":{...},"target":<optional qualified literal>}`.
It cannot change the node's tracker, operation, destination, credentials, or routes.
A file target and a declared node target must not both be provided, even when
they identify the same issue. A supplied target must be a qualified literal,
not a context selector or JSON null. Arguments are required and must be an object.
Duplicate keys (including nested ones), extra envelope fields, malformed data,
unsupported versions, and mismatched operation schemas produce a local rejection
without a provider call. Loading still only checks the path declaration.

Construct `runner::issue_files::DirectoryWorkspace` from an explicitly selected
`cap_std::fs::Dir` and a positive worker capacity, then supply it through the mux's
`with_workspace`. No workspace root is discovered implicitly. The caller selects
the initial directory capability; relative components are then opened with
`open_dir_nofollow` and final files with `FollowSymlinks::No`. Contained symlinks
are refused too. Only regular files are accepted; Unix FIFO opens cannot block
waiting for a writer. The locked filesystem dependencies are `cap-std` and
`cap-fs-ext` 4.0.3.

`IssuePreparationLimits` defaults to a 1 MiB request-file limit and a 30-second
read deadline. `with_preparation_limits` can lower the input-byte limit or change
the positive finite deadline; the concrete typed request also has a 1 MiB ceiling.
Raw bytes and parse diagnostics never become rejection receipts. Dropping or
timing out an OS read does not forcibly stop a kernel call: its bounded-worker
permit remains held until the read finishes. These are directory-capability
checks, not an OS sandbox against hostile mounts, directory moves, or other
processes with filesystem authority. Default filesystem safety tests ran on
Linux; Windows/macOS behavior is not claimed live-verified.

A durably prepared visit does not call the file port again, even if its file is
changed, deleted, or replaced by a symlink. It reuses the exact request, target,
and fingerprint. The runner stays responsive during reads; pause can discard an
unprepared read without inventing provider-send evidence. Result publication is
a separate stage, described below.

## Data contracts available now

`agentic_delivery_manager::issues` exports typed contracts and explicit credential
helpers. Importing it does not start a client, inspect the host environment, access
a tracker, or select work.
Call contract `validate()` before accepting programmatically constructed or decoded
requests/results; Serde enforces wire shape, not every semantic invariant.

| Operation | Meaning |
| --- | --- |
| `capabilities` | Implemented operations and scoped availability evidence |
| `metadata` | Native statuses, labels, assignees, field or relationship metadata |
| `list` | Bounded native text/filter query with explicit pagination |
| `get` | Read one qualified native issue |
| `create` | Create with explicit requested fields; expose native defaults |
| `update` | Explicit field patch; omission differs from clearing/replacement |
| `transition` | Request a native state/status, not a universal ADM lifecycle |
| `comments_list` / `comment_add` | Read native comments / append one requested body |
| `relations_list` / `relation_add` / `relation_remove` | Explicit native relationships and direction |

The issue contract has its own `schema_version = 1`, independent of project schema
or run-store versions. Every operation has `succeeded`, `not_found`, `unsupported`,
`conflict`, and `failed` outcomes. Collection operations also have `empty`. An empty
page says nothing about proposal completion or work readiness. Unknown effects are
`IssueEvidence::Uncertain`, **not** a failure outcome and not permission to retry.

An issue reference retains its connection, provider scope, and native ID. Repository
numbers, global API IDs, and display names are distinct. Opaque task/proposal IDs
are not native issue IDs. `BlockedBy` means the source depends on the other issue;
`ChildOf` means the other issue is its parent, not necessarily a prerequisite.

Patches distinguish an omitted field from `{"change":"clear"}` and
`{"change":"set","value":"..."}`. Collections use either explicit `set` or a
nonconflicting add/remove `delta`. Unknown core fields fail decoding. Native
provider fields remain requested data, but do not gain permission from being
present: an integration must explicitly advertise and authorize each field before
mutation. There is no arbitrary HTTP/GraphQL/CLI escape hatch.

Native states retain their names/IDs. Capabilities distinguish implemented support
from available, unavailable, and unknown environmental availability. They must not
silently treat unsupported fields as ignored or query errors as empty results.
Pages carry continuation and completeness information; page sizes are bounded to
100 in the current contract. The implemented transports and shared operation
budget impose additional host-controlled size/time/request/concurrency bounds;
see [HTTP](issue-http-transport.md), [native process](issue-native-process.md),
and [provider safety](issue-provider-safety.md).

## Version policy

- Existing version-1 manifests and frozen factories retain their canonical
  representation; serialized factories omit tracker fields entirely. Legacy stores
  remain inspectable without changes. As approved during integration with execution
  adapters, resuming a store-v1 run requires the existing explicit atomic migration
  to writable store format 2 first; it preserves frozen definitions and progress
  and neither enables trackers nor starts work.
- Frozen factory version 2 includes named, nonsecret `issue_trackers` settings.
  Header format 2 must contain a version-2 factory. Both manifest versions can
  load offline; version-2 connections use strict provider-specific settings.
  URLs require HTTPS and contain no embedded credentials. Runtime credentials are
  represented only by environment-variable references, not resolved during loading.
- All new writable SQLite stores use format 2, independently of frozen
  factory/header versions. A header-v1 store has no issue tables; a header-v2 store
  requires `issue_operations`, `issue_bindings`, `issue_results`, and
  `issue_reconciliation`. Legacy store-v1 cannot contain an issue-capable header.
  Inspection retains legacy tables and wire data; migration changes only store
  metadata, not the frozen factory. Prepared-request and explicit binding record types
  validate run/visit/operation attribution, request/connection fingerprints, frozen
  inline arguments, and qualified targets. Prepared and may-have-started transitions
  now commit under the store's single writer, with no send permit returned before
  commit. A lost acknowledgement returns no permit; a committed send boundary
  cannot regress or release another permit on reopen. Confirmed results and artifact
  publication acknowledgements are durable, immutable, and tied to final receipt
  fingerprints. Direct runner execution, local publication, and all six native
  provider adapters are implemented and tested with explicitly supplied fakes;
  live compatibility and production execution setup are not verified.
- Unknown versions, mixed header/factory versions, and tracker extensions in legacy
  snapshots fail closed. No saved store or factory is silently migrated.
- The captured declaration API is part of a factory fingerprint. New loads after
  an API change can have a new fingerprint; this never changes a saved snapshot's
  original captured bytes or fingerprint.

The genuine [legacy fixtures](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/tests/fixtures/issue-legacy-v1/README.md) were
produced by the original committed implementation, not by the new serializer.
They preserve an example factory, SQLite snapshot, pending human question, and
command history. Recovery tests prove the completed command is not run again.

## Durable send boundary

The version-2 store exposes `prepare_issue` and `release_issue` to its sole owner.
Preparation commits the visit and immutable resolved request together. Release
commits `MayHaveStarted` before returning a non-cloneable `IssueReleasePermit`.
This is a local authorization boundary, not an exactly-once network guarantee.
After a lost commit acknowledgement, inspect or reopen: a surviving `Prepared`
record proves no send was released; `MayHaveStarted` requires reconciliation,
including a crash immediately before the actual call. Neither empty adapter memory
nor matching remote fields can reset this boundary.

`RunView.issues` exposes validated journal/binding records alongside the existing
state. Version-1 snapshots remain byte-compatible and have no issue journal tables.
The source contract for an immutable request must match its frozen node and
connection; changing a runtime file later cannot replace an already prepared
request.

`record_issue_result` accepts a sanitized typed result with run, visit, operation,
writer epoch, and request fingerprint attribution. The immutable receipt is saved
before the workspace publisher may acknowledge its exact byte digest. A successor
cannot receive an issue completion until a declared artifact is acknowledged; lost
acknowledgements require inspection/reopen, never another create/comment call.
Duplicate identical results do not consume another revision or route. Conflicting
results, foreign targets, and publication rollback are refused.

Pre-dispatch input failures use `record_issue_rejection`: they retain a sanitized
local rejection and declaration digest, not raw invalid input or a fabricated valid
request. Local completion does not assert an external start. Version-2
`issue_results` rows and existing visits/counters are checked together; final
completion and route/counter/archive facts remain one transaction. Diagnostics
have a 64 KiB durable ceiling and receipts an 8 MiB ceiling.

## Direct execution boundary available now

See the [complete fake-only library example](issue-runner-library.md) for explicit
construction, bindings, repository handoffs, and guarded reconciliation without
command/harness adapters or production tracker effects.

Construct `runner::issue_execution::IssueExecutionMux` with an explicit
`IssueExecutor` and optional existing agent/command `ExecutionPort`. Supply the
credential port with `with_credentials`; otherwise credentials are disabled. Pass
that mux to the existing `Runner::spawn`. No production registry, HTTP/process
client, environment credential lookup, or command/harness adapter is selected
implicitly. Ordinary requests go only to the supplied delegate; typed issue
inspection/cancellation never falls back to it.

Preparation runs off the coordinator thread and checks actual resolved credentials
before committing the concrete request. `IssueAuthorization` is in-memory only and
bound to exact request/destination fingerprints. `IssueDispatch` requires a durable
send permit; cloned dispatch metadata shares one consuming capability. Typed SDK
results are scrubbed before delivery, persisted before final completion, and their
in-memory cache is released only after that durable acknowledgement. Unknown
execution never becomes a failed route or authorizes a repeat call.

The current inline, no-result-file path is exercised by `tests/issue_runner.rs`
without any command/harness adapters. Request-file execution is covered in
`tests/issue_files.rs`; publication and successor barriers are covered in
`tests/issue_publication.rs`. The public `RequestKind`, `Evidence`, and
`Completion` enums have new issue variants; exhaustive library matches must be
updated. No change to legacy command outcomes or saved version-1 bytes is implied.

## Result artifact publication and recovery

A declared `result_file` projects the exact compact JSON `IssueResultReceipt`,
including its run, visit, operation, request fingerprint, origin, and typed result.
The receipt's SHA-256 is the publication digest. Paths expand only run/token/visit
placeholders, encoding each identity as one literal component. Result files are
not generic node-output bindings or proof that an unrecorded operation executed.

`DirectoryWorkspace` publishes through the explicitly supplied workspace port.
It opens each parent without following symlinks, creates missing parent directories,
and refuses symlink/nonregular destinations and reservations. Same-directory
exclusive temporary files are fully written and synced, then hard-linked into
absent names atomically. Nothing is renamed over an existing file. A durable
`.adm-issue-<filename-hash>.reservation` sidecar records run/visit/operation and
content digest; retries accept only identical reservation and receipt bytes.
Artifacts cannot use the backend's reserved `.adm-issue-` filename prefix. Unix
files are created with mode 0600. Filesystems must support same-directory hard
links and directory syncing; unsupported cases fail closed, with no copy/overwrite
fallback. As with reads, this is not a sandbox against an actor able to move
opened directories or mutate files after verification.

The coordinator commits the result first, publishes asynchronously, acknowledges
that exact digest in SQLite, and only then accepts the completion/route. Even local
input/credential rejections publish their declared receipt before taking failed.
A publication failure or timeout preserves the original result/outcome and blocks
successors; it never turns a successful create into failed or repeats it. Inspect
the retained result, repair the local workspace/permissions/collision, and reopen
to retry only publication. An active recovered visit rechecks/reprojects its result
even if publication was acknowledged before interruption. Already completed visits
are not reexecuted. Output files remain user-controlled repository handoffs, not
an environment-loss durability guarantee or automatic Git commit.

Publication has a separate 30-second filesystem-call deadline, configurable through
`with_publication_deadline` to a positive representable duration. A timed-out kernel
job may finish later while retaining its bounded worker permit. The controller
reports unconfirmed local progress rather than a false clean stop. A normal pause
waits for publication, retains a completed receipt without releasing successors,
and resumes the remaining route later. Default tests use explicit fake providers
and exercise lost filesystem acknowledgements and SQLite commit faults, not live
tracker effects.

## Capacity, clocks, and cooperative stops

Issue preparation, provider calls, and local publication share the runner's global
`Options::max_in_flight` bound with agent/command work. A confirmed result still
holds its slot while its artifact is pending; other ready branches are retained.
Asynchronous reads/publication do not block control handling. Nonhuman preparation,
publication, and cancellation delay remain chargeable under the runner clock policy.

Pause/expiry/shutdown cannot turn successful local request cancellation into proof
of remote nonexecution or quiescence. Released calls without an attributable result
stay reconciliation-required, with no outcome route or runtime-handler bypass.
Grace expiry produces an unclean stop, not a successful pause. Shutdown starts its
own cooperative stop grace; simulated-clock embedders must advance that clock for
its deadline just as for earlier stop requests. These traces use explicit fake
integrations in `tests/issue_scheduling.rs`, not live transport cancellation tests.

## Explicit context bindings

Supply `runner::issue_bindings::IssueBindingPort` through the mux's
`with_bindings`. Its nonblocking `lookup` receives the run, token, node, opaque
proposal/task context, branch lineage, named connection, and requested context.
It returns a qualified `IssueRef`, or `None` to wait. With no supplied port,
context targets wait; ADM does not parse IDs or ask a tracker to select an issue.
The existing `ContextPort` still supplies task identity separately.

Missing bindings consume no visit/operation identity, credential lookup, or
provider call. Tick/reconcile checks can observe newly supplied bindings. Once a
visit is prepared, its target and binding snapshot are immutable, including
across binding changes and restart. The binding ledger indexes the latest captured
snapshot per token; it is not the live binding authority. A later workflow node
can change its opaque task without invalidating the earlier visit's history.
Query results never populate either context port or create an ownership claim.
See `tests/issue_bindings.rs` for waiting, parallel isolation, explicit query
handoffs, and historical-context checks.

## Offline operation inspection and explicit reconciliation

`RunStore::inspect_issue(root, run, operation)` returns a read-only, committed view
of the visit, prepared request, send stage, result/projection, uncertainty, and
reconciliation provenance. It accepts no credential or tracker port. Matching a
remote title/status, an empty adapter ledger, or a timeout never resets a released
send or fabricates a completion.

The sole writer can `mark_issue_uncertain` with current attribution, revision, and
a bounded sanitized reason. `reconcile_issue_result` requires an explicit
`IssueReconciliation`: matching run/visit/operation/request fingerprint, current
writer epoch and revision, sanitized result/provenance, and a completion/quiescence
attestation. Result and evidence commit atomically; the original request stays
immutable and no graph route is taken by this call. A later artifact/receipt stage
still has to finish. Stale, foreign, already resolved, or nonquiescent attestations
are refused.

**Trust boundary:** this is an embedding-supplied attestation, not an independently
verified remote fact, authenticated operator identity, distributed fence, or
exactly-once guarantee. The embedding decides who may supply evidence. There is no
new reconciliation CLI/TUI, automatic remote-state inference, or blind send replay.
An unresolved released operation also prevents a false quiescent pause, even if a
caller attempts to mark its local visit suspended.

## Execution safety and remaining integrations

Direct runner dispatch, explicit context bindings, contained request/result files,
and durable send/result stages are implemented, with uninterrupted/restart trace
comparisons and a complete fake-only construction/reconciliation example.
The [bounded HTTP/TLS transport](issue-http-transport.md) is available separately.
The [native-process boundary](issue-native-process.md) requires an explicitly
supplied tracked-descendant scope, with no uncontained fallback. [Shared provider
classification/budgets](issue-provider-safety.md) are implemented. [Backlog.md](issue-backlog-md.md)
[Beads](issue-beads.md), [GitHub Issues](issue-github.md), [Linear](issue-linear.md),
[GitLab](issue-gitlab.md), and [Gitea](issue-gitea.md) pass shared fake basic conformance;
integrated fake runner acceptance also passes. See the
[provider support inventory](issue-provider-support.md) and
[verification record](issue-verification.md); no live smoke checks are claimed.
File handoffs do not imply automatic query-to-task binding.

Runtime credentials use explicit references and a `CredentialPort`; factory loading
never constructs or calls that port. The opt-in `EnvironmentCredentials` reader
looks up only the requested variable. `NoCredentials` fails explicitly. Rotation
changes the resolved value, not the frozen destination. `Secret` has redacted
Debug/Display and cannot be serialized, deserialized, or cloned; it is an ephemeral
transport value, not a memory vault.

Before preparing a request, the execution layer must use `CredentialRedactor` with
the actual resolved call credentials: requests containing those values are rejected,
not silently rewritten and posted. Typed provider results and diagnostics can be
scrubbed into `SanitizedIssueResult`; redaction covers nested strings and keys,
records whether redaction occurred, and rejects ambiguous/invalid resulting
evidence. No raw response dump is retained. The explicit HTTP client uses scoped
credential capabilities, verified HTTPS, finite bounds, and no redirects/retries;
provider composition is still pending. Credentials are never added to harness
configuration. Native local adapters may use user-provisioned `bd` or `backlog`
protocols inside the integration; this does not turn the workflow node into a
command wrapper. No installation, initialization, login, tracker server startup,
Git commit/push, ownership, heartbeat, automatic progress posting, closure, or
cross-tracker synchronization is implicit.

Cancelling local work cannot prove a remote mutation did not apply. The
journal distinguishes prepared, possibly sent, confirmed result, artifact projection,
and final route stages. A possibly sent call without attributable evidence blocks
advancement rather than being silently repeated. This is not an exactly-once
external-effects or distributed-fencing guarantee.

## Current verification

```sh
cargo test --test issue_contracts --test issue_configuration --test issue_legacy_fixtures --test issue_wire_versions
cargo test --test issue_definitions --test issue_cli --test issue_example --test issue_documentation
cargo test --test issue_http --test issue_process
```

The documentation test checks all 65 scenario mappings, real executable test
attributes, and active/unique-archive lookup. Planned rows fail the completed
inventory check. Provider and integrated acceptance run with fakes; loopback TLS
checks validate transport behavior, not provider compatibility. No sandbox/live
tracker smoke checks have been opted into or claimed as passed.
