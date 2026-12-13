# GitHub Issues adapter

The direct Rust adapter implements repository-scoped REST list/search/get and
native metadata/capabilities, create/update, and explicit native state changes.
Native comments and conditional dependency/sub-issue operations are also
implemented. All six providers pass shared fake conformance and integrated fake
runner checks; see [verification boundaries](issue-verification.md). No live
account, permission tier, or self-managed host compatibility is verified.

## Protocol and scope

Every request uses `X-GitHub-Api-Version: 2026-03-10` and GitHub's JSON media type.
`tests/fixtures/github-2026-03-10/source-protocol.json` captures exact official
**versioned** OpenAPI excerpts and the full source digest from immutable
`github/rest-api-description` commit
`0c949b6ae5e662b4f8bbb697f0a73bb543e400fc`. It is not evidence of live account,
enterprise edition/version, feature rollout, or permission compatibility.

The embedding explicitly supplies the bounded HTTP client and credential resolver.
The frozen HTTPS API origin/base path and owner/repository are never inferred from
Git remotes, agent sessions, or a `gh` login. A configured self-managed `/api/v3`
base is allowed; no public-host fallback, redirect, CLI, installation, or harness
configuration occurs. API availability/permission remains unknown until a request.

Repository-local issue numbers and global integer API IDs remain distinct.
Returned issue/API repository URLs must match the configured origin/prefix and
repository (native case-insensitive owner/name), and an expected API ID cannot be
silently replaced. Pull requests are excluded, including direct get targets.
Transferred/missing/inaccessible targets do not cause redirect following or global
absence claims.

## Native queries and fields

Without text, list uses the repository issues endpoint and its native default
open-state filter. Text uses native lexical issue search: a quoted literal phrase
plus an explicit `repo:owner/repository is:issue` restriction, never arbitrary
caller-owned search qualifiers. Text-search default state follows GitHub search's
native default; specified open/closed filters remain explicit. Returned issue
scope is still checked independently.

State filters accept native `open`/`closed` names, both meaning native `all`; no
workflow/UUID mapping exists. Labels use native AND/comma-delimited filtering;
a literal comma-containing label is refused rather than split into other labels.
Assignee filtering accepts one unambiguous literal native login, not `none`/`*`
wildcards. Parent-composed queries remain unsupported in this stage.

The main status field is GitHub's native `state`, not an ADM lifecycle. Independent
public-preview planning status, when supplied, is retained separately as bounded
`provider_data.planning_status` (native ID/name/category), never flattened into
open/closed. Preview planning-state writes are not implied. Native state reason,
lock flag, and HTML URL are selected explicitly; raw API bodies are not artifacts.
Missing optional body/assignee projections are marked unavailable instead of
silently claiming known empty fields.

Native label/user API IDs are preserved separately from label names/user logins;
REST write selectors use the latter, not pretend that numeric IDs are names.
Metadata categories expose their own bounded pages. Follow a category continuation
by requesting that category alone. Static state/field metadata uses bounded local
windows; native label/assignee pages use validated Link headers.

## Native mutations

Create uses exactly one issue POST. Explicit default `open` is accepted as a native
creation constraint, not an extra transition; closed creation is unsupported
because it would need another mutation. Omitted optional fields are not sent.
Update pre-reads the exact non-PR target, then uses one PATCH with only supplied
fields. Description clear is native JSON null; collection replacement/clear sends
native arrays. Explicit transitions send only `state: open|closed`; independent
preview planning states and arbitrary provider fields fail before HTTP, never
becoming generic lifecycle hints. `state_reason` is observed metadata, not an
independently editable field in this adapter.

One-sided label add, single-label remove, and one-sided assignee add/remove use
their native incremental endpoints, not whole-list replacement based on a read.
Mixed add/remove, multiple label removes, combined collection deltas, or a delta
combined with another update field are explicitly unsupported because they need
multiple mutations. Whole-list set/clear can be combined with ordinary PATCH
fields. Native mutation acknowledgements must have the expected status, exact
qualified identity, and requested applied values; silently ignored permission-
limited fields or partial/malformed/lost replies remain uncertain.

Label delta responses contain labels, not an issue. Their own attributable native
acknowledgement is required **before** a bounded follow-up issue read supplies the
structured result. Current-field matching is never used instead of the mutation
acknowledgement. No mutation is retried after ambiguous connection loss, and a
failed follow-up remains uncertain rather than authorizing another send.

## Comments and conditional native relationships

Comments use the exact issue's comments endpoints with native integer comment IDs,
Markdown, optional user ID/login, and timestamps. Ordinary bot comments are not
invented GitLab-style system notes. No automatic progress template is appended.

The pinned versioned schema explicitly describes dependency and sub-issue APIs;
this is source evidence, not proof that a configured installation/account enables
them. Each relationship mutation first makes a bounded successful native feature
GET. A missing/inaccessible optional endpoint after captured basic issue reads is
scoped `unsupported`, not global feature/issue absence; authoritative permission
failures retain their own category. No alternative write is attempted. Native
ordinary `related` links and cross-repository relationship scopes are unsupported,
not approximated with comments or labels.

For `blocked_by(A,B)`, POST targets A's `dependencies/blocked_by` and sends B's
**global API ID**, not B's issue number. Removal addresses that API ID in the same
native endpoint. For `child_of(A,B)`, POST targets B's `sub_issues` and sends A's
API ID with `replace_parent: false`; removal uses the distinct singular
`sub_issue` endpoint/body. Existing parents are never forcibly replaced. Dedicated
expected-status responses with a captured native endpoint identity are the action
acknowledgements, not inferred matches from a subsequent query. Opaque relation
keys retain these scoped native endpoint identities because GitHub does not return
an independent edge UUID for these APIs.

Relationship collection pages explicitly enumerate native blocked-by pages, then
an independent parent-resource phase. This avoids conflating blockers and parents,
exceeding the requested page size, or automatically scanning both collections.
An empty dependency page can still carry a parent-phase continuation. A missing or
inaccessible optional parent resource returns `not_found` with native ambiguity, **not** a fabricated empty/exhaustive collection or a claim that the
pre-read anchor issue was deleted. Successful parent reads yield a separate
`child_of` edge. No inaccessible/disabled endpoint is silently skipped.

`tests/issue_github_comments.rs` checks native comments, conditional endpoint
probes, API-ID conversion, direction, parent separation, no forced reparenting,
explicit unsupported related links, and uncertainty without replay.

## Pagination and evidence

One request retrieves one page. `rel=next` must stay inside the exact frozen
origin/base, selected endpoint, filters, and next native page number. Cursors
retain the native page number bound to the frozen request; no arbitrary URL is
accepted from workflow data. Malformed/duplicate/foreign Link metadata cannot
become false exhaustion. A PR-only page can be empty **with more pages**.
GitHub's explicit `incomplete_results` and first-1000 search ceiling are retained
as incompleteness, never fabricated completion or an unbounded scan.

`tests/issue_github_reads.rs` and `tests/issue_github_writes.rs` use only fake HTTP. It covers scoped identity,
version/authentication, pagination, PR exclusion, filter refusal, metadata, native
search incompleteness, and missing/malformed/foreign responses. `tests/issue_provider_contracts.rs` also runs the same basic lifecycle fixture as
Backlog.md and Beads and checks closure occurs only for its explicit transition.
No `gh`/login or harness authentication is needed or configured. Installed CLI,
live API, and account-wide compatibility checks have not been performed.
