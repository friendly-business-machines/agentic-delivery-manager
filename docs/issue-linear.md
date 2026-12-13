# Linear adapter

The direct Rust adapter implements team-scoped GraphQL list/search/get and native
metadata/capabilities, create/update, and explicit native state changes.
Native comments and blocks/related/parent operations are also implemented.
Its shared basic conformance fixture passes with fake HTTP, as do all six
providers. Integrated fake runner checks also pass; see
[verification boundaries](issue-verification.md). No live account, workspace
permission, or feature availability is verified.

## Native protocol evidence

`tests/fixtures/linear-schema/source-protocol.json` records exact official
`linear/linear` SDK schema/client/error excerpts at immutable revision
`b797096f0d5a3a53c88e6203da9b657542e9d776`. The full schema SHA-256 is
`4dc7750383f906a7b772af021101c6a43b8976204b2c508361388f83441e0694`.
This is pinned source evidence, not a live schema/account/permission check.

The explicit client uses only the frozen HTTPS GraphQL endpoint and a resolved
credential capability. Personal API keys use `Authorization: <key>`; OAuth uses
`Authorization: Bearer <token>`. No key is put into query text, logs, or artifacts;
no login, tool/MCP injection, harness configuration, or authentication setup occurs.
DPoP and arbitrary custom headers are not implied by these two supported modes.

All issue requests use native UUIDs. Display identifiers such as `ADM-12` are
retained separately and never guessed into issue IDs or team scope. Every returned
issue must belong to the frozen team. Native state UUID/name, user UUID/name,
label UUID/name, Markdown, and a small allowlisted priority/URL/state-team
projection are preserved. Inherited state team IDs are retained rather than
invented as the issue's own team. Nested labels are bounded to 100 and explicitly
marked incomplete if their native connection has more; no implicit scan occurs.

## Queries, metadata, and cursors

List sends a native team-ID filter. Status alternatives retain native ID/name
conditions, labels use native per-label `some` conditions combined with AND,
assignee alternatives use native user UUIDs, and parent filtering uses the exact
native issue UUID. Names are not silently accepted where the native API expects
label/user UUIDs. Nothing picks the first result as a task.

Text search uses documented `searchIssues` with both explicit team ID and the
same native team filter. Caller text is a variable, never interpolated GraphQL.
Native search supports relevance/meaning and caps candidate retrieval; it is
reported as incomplete as an all-matching-issues inventory even when the native
candidate connection has no next page. This is not flattened into GitHub literal
phrase or Backlog text semantics.

One request returns one native page. `endCursor` stays opaque and is bound to the
frozen connection, operation, and query; malformed or nonprogressing continuations
are not exhaustion. Empty pages may have more. Metadata uses native `team.states`,
`team.labels`, and `team.members` connections (their own native scoped inventory,
not a claim to enumerate all workspace users/labels). Follow a category cursor by
requesting that category alone; static field metadata has bounded local windows.

HTTP-200 GraphQL errors are not successful empty data. Native Linear
`extensions.type` authentication, permission, rate-limit, input, feature, and
usage-limit failures are typed and sanitized. Unknown/partial errors cannot become
success; native error messages are not used to infer global absence. Queries,
variables, raw API responses, and SDK error dumps are not persisted as diagnostics.

## Native mutations

Create sends one `issueCreate` with the exact team UUID. A supplied native state
ID/name is resolved through a bounded `team.states` filter, including the native
inherited-state inventory; an ambiguous name is conflict, never a first-state
guess. Without a supplied state, the provider's own initial state remains native.
Default-template application is explicitly disabled, and templates, imports,
delegation, team moves, and unsupported provider fields are not injected.

Update sends one `issueUpdate` after an exact target read. Omitted fields stay
absent. **Description clear is the native empty string**: Linear documents that
null leaves the description unchanged. In contrast, null for `assigneeId` unassigns
and an empty `labelIds` array clears labels. Labels support native replacement or
atomic `addedLabelIds`/`removedLabelIds`, including both directions with other
ordinary update fields in one mutation. No read-modify-write replacement is used.

Assignment is a scalar native user UUID. Multiple assignees or incremental
assignment operations reject before any HTTP; they are not approximated with
forced claims or current-field-based replacement. Transitions resolve the native
state and send only `stateId`, not parent-auto-close, delegation, or generic
lifecycle flags. Native server triage/automation remains user-controlled behavior,
not an ADM ownership guarantee.

Every mutation requires its own `success: true`, required native issue data, exact
UUID/team attribution, and the requested applied fields. False/missing success,
partial data/errors, lost replies, and broad native input/usage errors without
transaction evidence remain uncertain and are never replayed. A matching current
field snapshot is not used instead of acknowledgement. A bounded nested-label
projection cannot confirm a complete requested label replacement when truncated.

## Native comments and relationships

Comments retain native UUIDs, Markdown, optional user attribution, timestamps, and
the exact qualified issue. A comment mutation requires its own success flag and
native comment result. No progress template, authorship override, imported time,
agent delegation, or synced-Slack-thread selection is supplied. Native mention and
subscription behavior remains provider/user-controlled, not an ownership promise.

Native `blocks` uses the blocker as `issueId` and blocked issue as `relatedIssueId`.
For `blocked_by(A,B)` ADM therefore sends B then A. Native `related` has no
meaningful direction. Both keep their actual native relation UUIDs. Collection
pages explicitly visit inverse relations, outgoing relations, then the independent
parent field; both block directions are represented faithfully as dependent and
prerequisite references, even when the dependent is not the queried anchor.
No automatic multi-page scan or dependency scheduling is added.

Parent/child is native `issueUpdate.parentId`, not a blocks relation or fabricated
relation UUID. Scoped parent-field keys preserve the observed child/parent UUIDs.
A different existing parent conflicts; removal checks the captured native parent
before sending null, rather than clearing an unrelated replacement.

Linear's native relation-create is an upsert: it can replace conflicting links.
The adapter makes a bounded 100-per-direction preflight before ordinary relation
creation. Conflicting types/directions return conflict; truncated preflight returns
unsupported instead of scanning unboundedly or blindly replacing links. Duplicate
creation can merge issues, and duplicate deletion can unmerge them: neither is
exposed as ordinary related. Deprecated similar/unknown kinds are also explicit
unsupported, not silently renamed. Relation delete checks exact native membership,
type, success, and deleted entity UUID.

These checks are not a remote compare-and-swap or distributed fence. Independent
editors can change a pair/parent between preflight and mutation; users must keep
such native selections stable when that distinction is safety-critical. No
exactly-once or distributed ownership guarantee is claimed.

`tests/issue_linear_comments.rs` covers native IDs, direction, compound paging,
parent separation, duplicate merge/unmerge refusal, bounded upsert guards, and
uncertainty without replay.

`tests/issue_linear_reads.rs` and `tests/issue_linear_writes.rs` exercise these
contracts through fake HTTP, including API-key versus bearer selection and native
null/omission differences. `tests/issue_provider_contracts.rs` also runs the same
basic lifecycle fixture as Backlog.md, Beads, and GitHub with custom state UUIDs.
No Linear MCP/tools or harness authentication are installed or inferred. No live
service or installed-client compatibility is claimed.
