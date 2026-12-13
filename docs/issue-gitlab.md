# GitLab Issues adapter

The direct Rust adapter implements REST-v4 project-scoped list/search/get and
native metadata/capabilities, create/update, and explicit state changes.
Native notes and conditional related/blocking issue links are also implemented.
Its shared basic conformance fixture passes with fake configured hosted and
self-managed HTTP. All six providers pass the fixture and integrated fake runner
checks; see [verification boundaries](issue-verification.md). No live hosted or
self-managed version/tier/permission compatibility is verified.

## Protocol evidence and frozen destination

`tests/fixtures/gitlab-rest-v4/source-protocol.json` records unmodified official
REST-v4 documentation excerpts and full source digests at immutable GitLab revision
`c72a4cd9f844e0a2805d57ac53faa8fca24cc3ab`. Those documentation excerpts are
attributed/CC-BY-SA-4.0 licensed separately; see their `NOTICE.md`. This is not an
installation/edition/permission or account-wide live-compatibility check.

The embedding supplies an explicit HTTPS API base **including `/api/v4`**, client,
and PRIVATE-TOKEN credential capability. Hosted and self-managed origins/prefixes
remain frozen; no public-host fallback, `glab`, Git command, login, agent tool/MCP,
or harness configuration is introduced.

A configured numeric project ID or namespaced project path is resolved through an
exact native project read. Namespaced paths are encoded as one path segment, not
concatenated URL structure. The returned numeric project ID/path must match the
frozen selector; subsequent calls use that verified numeric ID so native Link
pagination remains on a stable canonical endpoint. This is a per-operation native
resolution, not distributed protection against independent project replacement.
Use native numeric configuration when logical path replacement matters.

Issue IID and global API ID remain distinct. Every issue must report the verified
native project ID; an expected API ID cannot be silently replaced. Artifacts keep
the frozen scope and separately projected native numeric project ID/path.

## Native query/metadata semantics

REST state is native `opened`/`closed`, not GitHub `open`, a label, or an ADM
lifecycle. Both states use native `all`; absent filters keep native defaults.
Ordinary issue listing explicitly selects `scope=all` and `issue_type=issue`;
incidents/tasks/other work-item types are not silently reclassified. Search is the
native `search` value over title/description. Caller punctuation stays query data.
Parent filters are unsupported rather than mapped to epics/work-item hierarchy.

Label filtering uses native comma-separated AND semantics; comma-containing names
and `None`/`Any` special-value collisions reject rather than becoming other queries.
Assignee filtering accepts one positive native numeric user ID, not a username,
wildcard, or guessed OR combination. Issue label projections carry native names
because that response does not provide label IDs; metadata labels preserve their
actual API IDs separately. User metadata preserves numeric ID and username.
Native categories have bounded pages and category-bound continuation.

Native Link/X-Next-Page continuation must retain the frozen endpoint, filters,
and next native page. Contradictory/malformed headers fail; missing continuation
metadata is explicit incompleteness, not invented exhaustion or an unbounded scan.
No total-count assumption is made where GitLab.com omits pagination headers.

## Native mutations

Create sends one POST for an ordinary issue. Explicit default `opened` is a native
creation constraint; closed creation is unsupported rather than silently adding a
second close mutation. Native assignee IDs are numeric, labels are names/CSV, and
no imported IID/time, discussion resolution, epic mapping, or workflow label is
supplied. Native label assignment can create missing project labels as documented;
this is the provider's behavior, not an extra ADM mutation.

Supplied create/update descriptions share the note quick-action preflight:
slash-command lines (including CR-obfuscated or conservatively fenced forms)
return invalid input **before any HTTP**, rather than executing hidden status,
assignment, or label changes and only detecting them afterward. Safe Markdown is
sent unchanged, not escaped. GitLab's native issue services interpret descriptions
as well as notes; this is not a comment-only restriction.

Omitted or blank create descriptions can invoke a project default issue template.
That server-controlled template can contain native defaults/quick actions; ADM
does not fetch, rewrite, disable, or certify it as inert. Users must select safe
project templates/automation. This native trust boundary is separate from the
preflight of supplied description text; unexpected returned fields or effects
remain uncertain, never permission to replay a mutation.

Update uses one native PUT after an exact target read. Omitted fields stay absent.
Description clear is an empty string; label replacement/clear is native CSV/empty
string; assignment clear is the native empty ID array. Label add/remove can share
one native PUT with other fields without replacing a list based on current data.
There is no admitted native incremental assignee API, so those requests are
unsupported rather than read-modify-write replacement or forced claims.

Transitions send only `state_event: close|reopen` for native `closed|opened`.
Account/edition limitations on assignment, permissions, and rate limits are not
assumed away; returned fields must confirm the requested native values. Optional
provider fields/lock-version assumptions are refused in this contract. In
particular, GitLab documents that **409 title/description conflicts may already
have applied label/state changes**. Such mutation responses remain uncertain,
not definitive no-effect conflicts or retry permission. Broad native validation
errors, malformed/lost replies, or partial/unattributed results similarly require
reconciliation without replay; known preflight validation errors occur before HTTP.

## Notes and native issue links

Notes preserve native IDs, author numeric ID/username, timestamps, and the native
`system` flag. Issue global ID, IID, and project ID must all match the captured
target. **Slash-command lines reject before HTTP**, including CR-normalized or
fenced forms conservatively: GitLab's native note service executes quick actions
before saving and some commands act during interpretation. Body data is never
silently rewritten or allowed to close/assign/link an issue via hidden commands.
Ordinary Markdown/delimiter lines remain literal. The native note size limit is
also checked before HTTP.

Links preserve native `issue_link_id`/detail `id`, not issue IDs/IIDs. `relates_to`
is informational. `blocked_by(A,B)` sends native `is_blocked_by` for A targeting
B's **IID** and verified numeric project ID. A normalized response may instead
report B `blocks` A; source/target and link type determine actual direction, not
request-order guessing. Parent/child, epic hierarchy, and cross-project links are
unsupported rather than synthesized or requalified into the frozen scope.

Native link writes require observed `/metadata` version 18.9+ because that release
introduced link IDs in native create/get/delete acknowledgements. A bounded native
links read supplies endpoint evidence; a missing/inaccessible optional endpoint is
scoped unsupported without declaring basic issue/global feature absence. Version,
feature rollout, edition, and permission remain separate: an Enterprise Edition
flag is not proof of a namespace's subscription or blocking-link access. Permission
denials remain permission errors, never empty collections or alternate writes.

The pinned Ruby links-list API includes pagination parameters but does **not**
call `paginate`: it returns a whole native array. ADM uses explicit query-bound
local windows over the bounded response, not invented server pagination. A
pagination-profile mismatch fails rather than falsely claiming exhaustion.
Delete resolves the exact native link, then requires its own attributable native
acknowledgement. Missing/malformed/lost mutation replies never trigger another
send or a matching-current-fields substitute.

`tests/issue_gitlab_comments.rs` covers native note/system metadata, quick-action
refusal, version/feature/permission limits, unpaginated-link windows, IDs/direction,
and uncertainty without fallback writes.

`tests/issue_gitlab_writes.rs` checks exact payloads, omission/clear/delta behavior,
explicit close/reopen, permission/rate categories, redaction, and native partial
conflicts. No label-based lifecycle approximation or automatic closure occurs.

`tests/issue_gitlab_reads.rs` exercises fake HTTP for configured hosted and
self-managed prefixes, path/ID distinction, IID/API-ID identity, pagination,
filters, metadata, and missing/foreign responses. `tests/issue_provider_contracts.rs`
runs the same native basic lifecycle fixture as Backlog.md, Beads, GitHub, and
Linear for both configured host shapes. No live service, permission category,
account/tier, or edition-wide compatibility is claimed.
