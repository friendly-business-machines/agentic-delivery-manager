# Gitea Issues adapter

The direct Rust adapter implements release-1.24 REST-v1 list/search/get and native
metadata/capabilities, create/update, explicit state changes, and supported native
label/assignee changes, native comments, and incremental dependency operations.
Its shared basic conformance fixture passes with fake HTTP. All six providers
pass that fixture and integrated fake runner checks; see
[verification boundaries](issue-verification.md). No live instance, permissions,
or server configuration is verified.

## Pinned native protocol

`tests/fixtures/gitea-v1.24.0/source-protocol.json` records exact release-1.24.0
Swagger/source excerpts and full digests at immutable commit
`7ed1e8987eb5da50b3ad5e3e863903cce45565b6`, reached through annotated tag object
`fb17373e976d22445a0bdf412aba2c03edbe644c`. Sources/license are attributed in the
fixture. These are not next/Forgejo schema assumptions, an installed-server check,
or account-wide live evidence.

Each non-capability operation first checks the native version endpoint. Only the
stable numeric `1.24.x` API line is admitted; development/next/newer versions and
Forgejo-shaped version strings are not silently treated as the pinned protocol.
The source pin is 1.24.0, not a claim that every patch/account has been live tested.
The embedding supplies the frozen HTTPS API base **including `/api/v1`**, explicit
client, and token credential capability. No CLI, login, Git operation, public-host
fallback, or harness tool/MCP/authentication configuration occurs.

## Identity, native fields, and filters

Repository owner/name, repository numeric API ID, issue `number` (native internal
`Index`), and global issue API ID remain distinct. Returned repository metadata
and issue API URL must match the frozen origin/prefix and repository. An expected
API ID cannot silently identify another issue. Native state names are open/closed.
Label/user numeric API IDs and label names/user logins are retained separately.

Unlike GitHub, Gitea 1.24 serializes `pull_request: null` for ordinary issues;
non-null pull metadata is excluded. The native list request also explicitly uses
`type=issues`. Null native assignee slices mean unassigned, not a guessed primary
assignee. PR-only pages can be empty with a continuation.

Search uses repository-scoped `q`, not an owner-wide global search. A NUL-containing
query is refused because the native implementation would silently discard it.
Assignee filtering uses one native login in `assigned_by`; parent filtering is not
invented from a UI sub-issue feature.

Label query values are **names**, while metadata and native writes use their
actual numeric IDs where specified. The pinned Swagger describes multi-label OR,
but the repository implementation uses its included-label search path instead;
ambiguous multi-label combinations are explicitly unsupported rather than claiming
a universal AND/OR meaning. A single label requires a bounded exact native roster
match before issuing the issue query, because nonexistent names are silently
removed by the native API and would otherwise broaden results. Missing/out-of-
window/ambiguous labels do not authorize a broader query or an automatic scan.
Returned records are checked against the requested literal label as well.

One request returns one native page. Next Links must preserve the frozen origin,
endpoint, query, limit, and native page progression. Native total count can confirm
exhaustion; missing or contradictory continuation information is not an invented
next page or false completion. Metadata categories have their own bounded cursors.

## Native mutations and partial effects

Create uses native numeric label IDs and assignee logins. It can explicitly request
native open/closed creation through the `closed` boolean in the same POST; this is
not a second ADM close request. The native implementation creates before attempting
close, so a close-precondition failure can still leave a created issue. Such a
response remains uncertain without another create or a title-based lookup.

Native PATCH returns **201**, not GitHub-style 200. Omitted fields stay absent;
empty body clears while null would leave the native pointer unset. Empty assignee
arrays clear assignment; incremental assignment is unsupported rather than a
read-modify-write or forced claim. Transitions send only native `state`.

The release-1.24 edit schema has **no labels field**. Label set/clear, add, and
single remove therefore use dedicated native label endpoints with numeric IDs.
Mixed add/remove, multiple removes, or labels combined with ordinary edits are
unsupported because they would require multiple mutations. Their own native
acknowledgement is required before a bounded issue read supplies the structured
result; lost acknowledgement is not replaced by that read or matching fields.

Pinned native source commits title/body before later assignment/state checks.
Even **403** can therefore follow applied fields; generic write 4xx, conflicts,
precondition errors, malformed/lost data, or unconfirmed fields are uncertain,
not definitive no-effect failures or retry permission. Authoritative pre-send/read
permission denial remains typed; native authentication/rate-limit rejections retain
their categories. No raw provider error/credential dump is persisted.

## Native comments and dependencies

Comments preserve native IDs, Markdown, optional author (including a native ghost
identity), and timestamps. Native `issue_url` is an **HTML issue URL**, not the API
URL; it must match the captured qualified issue's native HTML URL. Nonempty pull
request URL is not accepted as an issue comment. Ordinary comments are not timeline
system events. Unlike GitLab notes, literal slash text is not automatically
reinterpreted by this adapter as a command or rewritten.

Dependency operations use the documented `/dependencies` endpoint. For A blocked
by B, the URL names A and the body names B with native `owner`, `repo`, and
repository-local **index**, not B's global API ID. Native acknowledgements identify
the exact captured target. Scoped native endpoint keys preserve both identities
because the API does not return an independent edge ID. Cross-repository targets,
ordinary related links, and parent-child APIs are unsupported rather than
synthesized from labels/comments or assumed from newer/Forgejo/UI features.

A successful bounded dependency read is required before a write. Disabled,
missing, or inaccessible optional endpoints are scoped unsupported without
claiming the captured issue globally absent. Actual pinned release source returns
**201 for dependency DELETE**, despite its generated Swagger saying 200; the
adapter follows executable release source and tests this disagreement explicitly.

Dependency reads have native page/limit parameters but no next-link/count/has-next
metadata, can cap limits, and can redact inaccessible blockers. Therefore they
report **incomplete**, even on an empty page, not false global exhaustion. An
explicit query-bound numeric next-page probe is supplied as a native page address,
not a provider-issued opaque cursor or a promise that more records exist. ADM
never automatically loops or uses emptiness as an ownership/completion decision.
Invalid/redacted native records are not silently dropped into empty success.

`tests/issue_gitea_comments.rs` covers IDs, native HTML attribution, dependency
direction, source/schema disagreement, optional capability refusal, scoped
references, incomplete page probes, and uncertainty without replay.

`tests/issue_gitea_writes.rs` verifies exact schema/status/payload differences,
omission/clear/set/deltas, explicit state intent, partial rejection, and no replay.

`tests/issue_gitea_reads.rs` verifies fake HTTP identity/version/authentication,
null-versus-PR semantics, repository-scoped search, bounded native label validation,
pagination, metadata, and missing/foreign/incompatible responses. No live service
or installed tracker compatibility is claimed. `tests/issue_provider_contracts.rs`
also runs the same basic lifecycle fixture as the other five providers, with the
pinned version check, explicit token/origin, and only explicitly requested state
changes.
