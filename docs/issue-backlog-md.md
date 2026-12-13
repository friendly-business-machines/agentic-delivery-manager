# Backlog.md native adapter

`issues::backlog::BacklogMdAdapter` currently implements read capabilities, native
configuration metadata, bounded task list/search/get, create/update, and native
transitions, native comments, and direct dependency/parent reads. Incremental
relationship writes are explicitly unsupported. Its shared basic conformance
fixture passes with fake transport, as do all six providers. Integrated fake runner
checks pass; see the [verification boundaries](issue-verification.md). No installed
CLI, live service, or production native-process scope is verified.

## Pinned evidence

Protocol: Backlog.md **v1.57.4**, immutable source revision
`3f6349bae5c26abdf5ac528c3a9fdde723a9ab6c` in
[MrLesk/Backlog.md](https://github.com/MrLesk/Backlog.md/tree/3f6349bae5c26abdf5ac528c3a9fdde723a9ab6c).
`tests/fixtures/backlog-v1.57.4/source-protocol.json` records official source
SHA-256 values and exact excerpts, with the upstream license alongside. The tag
files were independently checked against this commit. JSON data fixtures are
hand-authored from that source contract, not output from an installed tool.

The adapter checks exact `--version` output `1.57.4` before ordinary commands and
requires `schemaVersion: 1` plus the correct `task-list`, `search`, or `task-view`
envelope and required typed data. Unknown versions do not silently inherit support.

## Explicit local safety prerequisites

Supply a `NativeProcessPort` bound to the frozen Backlog.md connection and an
embedding-owned [tracked-descendant scope](issue-native-process.md). No scope means
no launch. No tool install, init, migration, login, editor, server, Git commit/push,
or harness configuration path is supplied. The selected local cwd must already
have its own supported configuration; ancestors/legacy `backlog.json` cannot select
a different project.

Native resolution supports `backlog/config.yml` (then `.yaml`), `.backlog/config.yml`
(then `.yaml`), and `backlog.config.yml`, including an explicit contained custom
`backlog_directory`. No symlink traversal is permitted during preflight. Missing,
ambiguous, duplicate-key, unreadable, unsupported, or unsafe configuration fails
without running the tool or rewriting settings. Native config reads are bounded
to 64 KiB and run through the native port's bounded filesystem workers.

Crucially, v1.57.4 **runs migration before ordinary read commands**. ADM therefore
requires an already migrated config with explicit `auto_commit: false`,
`remote_operations: false`, `task_prefix`, `default_port`, and `auto_open_browser`;
nonempty legacy `milestones` are refused. It does not add missing fields or rename
drafts itself. Global `onStatusChange`/`on_status_change` callbacks are refused
unless an explicit empty string; YAML null is not an empty native callback.
Quoted/merged keys cannot impersonate flags ignored by the native lexical reader.
Users provision/migrate their tracker independently before running this adapter.

This preflight is not an OS sandbox or a lock on mutable user files. The embedding
must prevent configuration/store/executable replacement during calls. Native task
callbacks/hooks, caches, descendant processes, and tool internals are a separate
trust boundary; process tracking alone does not constrain filesystem permissions,
network access, internal reads/writes, or arbitrary provider-side automation. No
absence of per-task native hooks or exactly-once remote effects is promised.

## Read semantics

- States are configured native names, including custom states; no universal lifecycle
  or synthetic state UUID is introduced. Configured labels are names/identifiers.
  Free-form assignee handles are preserved, but `default_assignee` is **not** reported
  as a complete user roster: assignee enumeration is explicitly unavailable.
- Lists use `task list --json --max-count=N --skip=N`. Pure text/status search uses
  `search --type=task --json` with terminal `--` data; search plus label/assignee/parent
  filters uses native `task list --search=...`. These preserve their native ordering,
  fuzzy-search and filter semantics, not a client-synthesized universal ranking.
- Multiple labels use native all-label semantics. One assignee filter is supported;
  multiple assignees, unrepresentable CSV values, foreign parent scopes, and state
  UUIDs are rejected rather than dropping fields. Native metadata can require
  exact configured state names.
- `total`/`nextSkip` become explicit query-bound opaque continuation and completeness.
  One window is returned, never an automatic full-project pagination loop. Cursors
  bind named frozen connection, operation, filters, and page size. Native changes
  between offset windows are not a snapshot-isolation guarantee.
- Compact list/search records mark `description_available: false`; get returns exact
  native Markdown. The allowlisted `direct_dependencies` projection comes from
  `dependencies`, never the derived `dependencyGraph`, transitive nodes, or `isReady`.
  Parent references remain separate. No task is selected, claimed, or scheduled.

## Mutation semantics

Create uses `task create --plain` with explicit field flags and terminal `--` title
data. **The pinned `--plain` output is a formatted task, not a bare ID.** The codec
parses its fixed optional `File:` preamble and first `Task <ID> - <title>` header,
then performs one JSON view of that attributable created ID. It does not search by
title, accept guessed fields as create evidence, or retry after lost/malformed output.

Updates/transitions first verify the exact qualified native target (not a human CLI
alias), then invoke one `task edit --plain` mutation and one JSON verification read.
The initial read supplies no replacement values: omitted fields produce no flags.
Native case/legacy alphanumeric IDs are preserved; use the exact native reference
from a query rather than expecting ADM to rewrite a frozen target alias.

Title/description text is passed unchanged as argv data; returned Markdown is the
native stored/read value, including upstream normalization (for example, create
trims title edges). Clearing description sends `--description=`. Labels support
native set (`--label`), clear (`--clear-labels`), and incremental add/remove flags
in the same mutation. Assignees support native set/clear, including multiple handles,
but not incremental changes: no whole-collection read-modify-write is invented.
Empty/omitted create collections retain native defaults instead of an ADM default.
Unsupported provider fields or values that cannot be represented exactly by the
native CSV grammar reject the entire requested mutation before any write.

Transitions send the explicitly requested configured native status name only. No
completion, claim, ready-task selection, or synchronization command is added. Native
hooks/automation triggered by a user-requested change remain the native trust boundary
above. Nonzero mutation exit, lost streams, malformed/wrong confirmation IDs, missing
verification data, or exhausted verification budget remain uncertain; stopped scopes
and matching current fields cannot authorize replay or a failure route.

## Comments and relationships

Comments are native append-only discussion entries: `task edit --comment=...`, not
notes/description replacement. Lists page a bounded native JSON task view. IDs are
**per-task native comment indices**, not globally authenticated UUIDs; authors are
native optional labels, not a verified operator/user identity. The native tool
normalizes CRLF and trims comment edges, so ADM rejects any supplied body that
would change under that normalization **before reading/editing the task**. This
includes leading indentation, leading/trailing whitespace, and CRLF bodies; it
never turns an indented code block into a heading or silently rewrites the input.
Interior indentation, paragraphs, and Markdown hard breaks remain unchanged.
Standalone `---` lines (including native Unicode line/whitespace cases) and reserved
`<!-- COMMENT:` / `<!-- COMMENTS:` markers also reject before a mutation.

Append requires the native edit acknowledgement and a JSON verification with one
new expected index, the exact requested body, and unchanged captured old
entries. Missing acknowledgement or competing index changes stays uncertain. An
existing matching comment alone does not prove this append executed. This is not a
distributed claim or fence against independent file edits.

`relations_list` reads direct `dependencies` as `blocked_by(issue, dependency)` and
`parentTaskId` as `child_of(issue, parent)`. It never reads edges from derived
`dependencyGraph`/readiness, reverses blocker direction, or treats parent as prerequisite.
Relationship IDs identify native field slots (`dependencies:<task-id>` or
`parentTaskId:<task-id>`), **not** provider-issued edge UUIDs or write authorizations.
These bounded local views have ordinary explicit continuation/completeness.

The pinned native `--dep` only replaces the dependency list; ADM's incremental
`relation_add`/`relation_remove` return unsupported with no write or whole-list
read-modify-write. Parent/related-link edits are likewise not approximated using
notes, labels, references, or Markdown. Capabilities separate readable relationship
kinds from unsupported write operations.

`tests/issue_backlog_reads.rs`, `tests/issue_backlog_writes.rs`, and
`tests/issue_backlog_comments.rs` exercise these stages through the fake process scope.
No installed Backlog.md CLI, real containment backend, or live store was verified.
