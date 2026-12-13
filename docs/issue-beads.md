# Beads native adapter

`issues::beads::BeadsAdapter` supplies bounded list/search/get, capabilities,
native status/field metadata, create/update, explicit native status changes,
comments, and native dependency/related-link operations. Its shared basic
conformance fixture passes with fake process transport. GitHub passes fake HTTP
conformance, as do Linear, GitLab, and Gitea. Integrated fake runner checks pass;
see [verification boundaries](issue-verification.md). No installed `bd`, live
Dolt topology, or production native-process scope is verified.

## Immutable source evidence

Beads **v1.4.0**, commit `98652e20e06d6e1f5d20c54533dd5640119f6bc2`, annotated
tag `af188ee9246c7a24eea9a6fdcc5a92ce0fee8bd8`. The original steveyegge/beads
repository redirects to gastownhall/beads. The tag is unsigned; content hashes
are provenance, not a verified publisher signature. Official source/excerpts,
SHA-256 values, and upstream JSON corpus are captured in
`tests/fixtures/beads-v1.4.0/source-protocol.json` with its upstream license.

No installed `bd`, live Dolt/server/proxy, account permission, or real process-scope
implementation was tested. The version/topology claims below are pinned source
contracts, exercised through the fake process port, not live smoke evidence.

## Explicit selection and safety preflight

The selected cwd is the frozen local project root. It must already contain its
own `.beads/metadata.json` and `.beads/config.yaml`. Native protocol requests set
fixed `BEADS_DIR=.beads`, `BD_JSON_ENVELOPE=1`, and disable implicit machine-global
shared-server selection through its native environment aliases. Workflow data
cannot supply arbitrary environment variables. Ancestor discovery, legacy metadata
migration, redirect/dotenv/prefix-route files, and implicit contributor routing are
refused rather than followed. Config reads use bounded no-symlink capabilities.

Require existing explicit Dolt metadata with database and project identity and
agreeing YAML `dolt.mode`, `routing.mode: explicit`, `routing.default: .`. Require
explicit false `dolt.auto-start`, `dolt.auto-push`, `backup.enabled`, `import.auto`,
`export.auto`, and `export.git-add`, and `no-hooks: true`. ADM never writes those
settings. Native embedded storage and explicitly configured external SQL servers
are admitted under these prerequisites. Server metadata/YAML host and port must agree; a conflicting
recorded port fails closed, never falls back to a phantom embedded database.

Read calls explicitly pass **`--readonly`**, not just a command such as `list` which
happens to be classified as a read. In v1.4.0 those are different: classified reads
can retain startup/maintenance, while strict readonly disables auto-start and the
maintenance net and uses a write-refusing embedded open. Missing infrastructure
fails without install/init/server-start, migration, or Git mutation commands.
`tests/issue_beads_reads.rs::beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback`
exercises both an unavailable executable and a refused prestarted-server read
through the actual Beads adapter, asserting typed infrastructure failures, exact
read-only commands, no fallback, and unchanged configuration/store directories.

### Why proxied-server preflight currently refuses

The pinned CLI refuses strict `--readonly` for proxied-server mode. Its proxy
construction can spawn a persistent `bd db-proxy-child` when no suitable proxy is
running, including for an external Dolt server; the ordinary Dolt `auto-start`
setting is not a verified no-spawn control for this helper. Checking a prestarted
proxy does not disable fallback if it disappears. Consequently this topology is
refused **before native launch** under the agreed no-implicit-start safety rule,
not approximated or treated as an empty database. Conditional proxy support needs
a verified fail-closed native no-spawn contract; no exemption from the safety rule
or permanent product requirement has been assumed.

A tracked process scope is still required for every admitted call. Tracking is not
an OS permission/network sandbox, a distributed lock, or independent verification
of native internals. Embedders must prevent store/config/executable replacement
during a call. Native Dolt storage commits are distinct from repository Git commits;
the mutation policy below adds no repository Git action.

## Native read differences

- Exact scoped native IDs and statuses are preserved. An abbreviated/different
  returned ID cannot rewrite a frozen target. No call to ready/claim/heartbeat,
  reclaim/sync, or current-task inference is introduced.
- JSON requires schema-1 envelopes and typed required data, using the fixed native
  envelope environment opt-in. Flat/unknown envelopes or missing data do not become
  empty successful results. Native `version --json` must report `1.4.0`.
- List/search requests use explicit finite `--limit=N+1` lookahead. Embedded/direct
  server CLI `--offset` is unavailable in this baseline. An extra row therefore
  produces **incomplete, no continuation**, not a false complete page or fabricated
  cursor; there is no automatic rescan. At most N (maximum 100) rows are returned.
- Text uses the native search `--query=` value; labels use native AND semantics,
  multiple statuses native OR semantics, and one assignee is supported. Unsupported
  parent+text combinations or literal CSV values reject rather than dropping filters.
  Native default status/search ordering is not replaced with an ADM lifecycle.
- Status metadata combines the seven pinned native statuses with bounded native
  `config get status.custom` values, validating native category syntax and returning
  the custom names without mapping them to a generic completion state. Unimplemented enumeration categories
  are explicitly unavailable, not a made-up roster or empty label inventory.

## Native mutation evidence and omission

Writes additionally require an already provisioned `.beads/.local_version` equal
to `1.4.0`, before native launch. ADM does not advance that marker or run an upgrade.
A strict native read verifies the existing store/target before the one mutating
command: create reads native custom-state configuration, while edits verify the
exact qualified issue and transitions also verify the native vocabulary. Old values
never form a client-side replacement transaction.

Create uses `create --repo=. --title=... --json`; update and transitions use native
`update <exact-id> --json`, with only explicitly requested flags. Description clear
is an inline empty value, distinct from omission. A literal `-` is refused because
this native protocol interprets it as stdin, not the requested literal text. Native
title normalization is returned as native data, not an ADM rewrite.

Labels support native set/clear/add/remove in the same CLI mutation. Beads has one
scalar assignee: set/clear is supported; multiple assignees and incremental changes
are rejected before writing rather than silently choosing one or doing read-modify-
write. Unsupported provider fields reject the entire mutation before any write.

Native transitions preserve state names, including configured custom states. There
is no added `--claim`, `--force`, `--continue`, `--claim-next`, current/last-touched
selection, ready/heartbeat/reclaim/sync command, or implicit close/reopen policy.
Beads' own assignment policy may still refuse a change; this integration does not
promise distributed ownership or bypass native arbitration.

An exit-zero schema-1 JSON create object or one-issue update array supplies required
native result identity/data. Wrong IDs, missing/partial data, nonzero mutation exit,
unsupported envelopes, or lost output remain uncertain. Matching current fields
cannot replace that attributable mutation response, and the SDK never replays the
write. Native internal Dolt commits are storage bookkeeping, not repository Git
commits/pushes or ADM-authored ownership claims.

## Comments and native edges

Comment listing uses `comments <exact-id> --json --readonly`; append uses
`comments add <exact-id> --json -- <literal Markdown>`. Terminal user text cannot
become another option or swallow a later JSON flag. Native string comment IDs,
issue IDs, optional author labels, timestamps, and body are preserved; notes or
descriptions are never used as a substitute. Native text normalization is returned,
and an unrepresentable stdin sentinel is refused. Beads permits Markdown delimiter
lines that Backlog.md reserves: provider differences are not flattened.

Dependency reads deliberately request `dep list <id> <id> --direction=down`:
v1.4.0 selects its raw-edge shape from the number of typed anchors and deduplicates
the duplicate anchor. This pinned batch form avoids its single-ID neighbor view,
which drops edges whose target has no local row. Warnings do not become a false
empty/exhaustive result. Unrepresentable native kinds or external-scope targets
return unsupported rather than being omitted or reclassified. Local comment/edge
windows remain bounded, query-bound, explicit continuations over a bounded native
response, not automatic discovery loops.

`blocked_by(A,B)` invokes `dep add A B --type=blocks`: A depends on B. `child_of`
uses `parent-child`, and a native informational related link uses `related`, not
another dependency type. Adding a different type over an existing native endpoint
pair returns conflict instead of silently replacing it. Removal resolves a scoped
opaque native endpoint key, retains an observed surrogate ID when available, and
requires the native `removed: true` acknowledgement. These keys are not portable
cross-provider UUIDs or distributed ownership claims.

Append/add/remove each require their own complete attributable JSON response.
Lost/malformed responses remain uncertain without native replay or inference from
matching current fields. No claim/ready/heartbeat/reclaim/sync, forced transfer,
repository Git operation, or automatic relationship scheduling is added.

`tests/issue_beads_reads.rs`, `tests/issue_beads_writes.rs`, and
`tests/issue_beads_comments.rs` exercise these stages through fake scoped native
calls. `tests/issue_provider_contracts.rs` also runs the same basic lifecycle fixture
as Backlog.md. No live provider or installed-tool smoke is claimed.
