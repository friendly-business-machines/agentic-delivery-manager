# Issue provider support

All six adapters required by `add-issue-tracker-integrations` implement the native
basic lifecycle fixture and pass through isolated fake transports. Optional
features remain provider-specific, not provider-wide unsupported placeholders.
Integrated fake runner acceptance passes; see the [verification record](issue-verification.md).
No live account, permission tier, native CLI, server topology, or real OS
process-scope service has been verified.

| Provider | Concrete adapter / basic conformance | Contract evidence |
| --- | --- | --- |
| Backlog.md | Implemented; shared basic fixture passes with fake process scope | v1.57.4 / immutable `3f6349bae5c26abdf5ac528c3a9fdde723a9ab6c` |
| Beads | Implemented; shared basic fixture passes with fake process scope | v1.4.0 / immutable `98652e20e06d6e1f5d20c54533dd5640119f6bc2`; see [topology safety](issue-beads.md) |
| GitHub Issues | Implemented; shared basic fixture passes with fake HTTP | Versioned REST `2026-03-10`; [scope/evidence](issue-github.md) |
| Linear | Implemented; shared basic fixture passes with fake HTTP | Official schema `b797096f0d5a3a53c88e6203da9b657542e9d776`; [native IDs/authentication](issue-linear.md) |
| GitLab Issues | Implemented; shared basic fixture passes with fake hosted/self-managed HTTP | Pinned official REST-v4 docs; [project scope/evidence](issue-gitlab.md) |
| Gitea Issues | Implemented; shared basic fixture passes with fake HTTP | Pinned release-1.24.0 schema/source; [scope/evidence](issue-gitea.md) |

`tests/support/issue_conformance.rs` defines one shared native lifecycle fixture:
capabilities/metadata, empty and nonempty list, text search, scoped get, create,
title **and** description update with other fields preserved, and explicit native
state change. `tests/issue_provider_contracts.rs` runs it individually and in
one all-six suite for Backlog.md, Beads, GitHub Issues, Linear, GitLab Issues, and
Gitea Issues, preserving their distinct native states and IDs. It explicitly
checks typed results and refuses provider-wide unsupported outcomes. All six pass; fake transport evidence is not a live compatibility or permission guarantee.

## Gitea Issues

See [pinned release-1.24 protocol and limitations](issue-gitea.md). Explicit
REST-v1 origins/token credentials, repository/index/API-ID distinctions, native
state, and null-versus-PR fields are preserved without next/Forgejo assumptions.
Native PATCH and dependency DELETE status differences are checked against pinned
source, not guessed from similar providers. Label writes use numeric IDs and
dedicated endpoints; unsupported combined/mixed forms are not multiple-write or
read-modify-write emulation. Partial rejections remain uncertain.

Native comments retain HTML issue attribution. Native dependency endpoints retain
qualified owner/repository/index direction and explicit incomplete page-address
probes. Disabled/unsupported related/parent kinds are not represented by comments
or labels. No CLI/login, installation, harness authentication, task selection,
claims, or automatic closure is added. Source/fake checks do not verify all patch
versions/accounts or live server configuration.

## GitLab Issues

See [REST-v4 scope, native mutations, notes/links, and evidence](issue-gitlab.md).
The same basic fixture runs against fake explicitly configured hosted and
self-managed origins. It distinguishes namespaced project selectors, numeric
project IDs, issue IIDs, and global issue IDs. Native state is opened/closed with
explicit close/reopen events, never status labels. Label changes use native CSV
set/add/remove; assignment uses numeric native user IDs and has no hidden
incremental read-modify-write fallback.

Supplied create/update descriptions and notes reject quick-action lines before
HTTP without escaping or rewriting literal Markdown. Native project templates
remain a separately documented server-owned trust boundary. Notes preserve system
metadata; their quick-action preflight is essential because
those can mutate issues before a note is saved. Native links preserve link IDs,
blocked-by/blocking direction, and explicit version/feature/permission limits;
parent/epic/work-item hierarchy is not synthesized. Native partial 409 conflicts
remain uncertain without retry. No `glab`, Git/login, tracker tool/MCP, or harness
configuration is supplied. A passing fake fixture is not an account/tier/edition-
wide live verification claim.

## Linear

See [official schema, native IDs, and authentication](issue-linear.md). All issue
operations are explicit GraphQL requests to the frozen endpoint/team. Native issue
UUIDs are not display identifiers; workflow state UUID/name, scalar user UUID, and
label UUIDs are not replaced with a universal lifecycle. Personal API keys and
OAuth bearer credentials use their native distinct header forms. No Linear MCP,
agent tools, permissions, or harness authentication are installed or inferred.

Native success flags and required result objects are mandatory, including for
HTTP-200 GraphQL responses. Description clear is empty string, assignment clear is
null, and label deltas use native added/removed UUID fields. Related/block edges
keep native UUIDs and direction; parent fields remain separate. Duplicate merge/
unmerge and conflicting upserts are guarded rather than exposed as ordinary
related links. Native preflight is bounded, not distributed fencing. Source
schema/fake evidence is not a claim that every account/permission/schema rollout
has been live tested.

## GitHub Issues

See [versioned REST protocol, native fields, and limitations](issue-github.md).
The HTTP client and credential resolver are explicit embedding capabilities; no
`gh`, login, installation, agent tool, MCP server, or harness-authentication path
is configured. Named HTTPS API origins/prefixes support explicitly configured
self-managed hosts without public-host fallback. Repository numbers, API IDs,
native state, and preview planning status remain distinct. Labels/user login
selectors are not confused with metadata API IDs. Closed state is sent only for
an explicit workflow transition, never automatic task completion.

Dependencies/sub-issues require the documented baseline and successful bounded
endpoint evidence; capability availability still depends on host/features/access.
No related-link emulation or forced parent transfer is supplied. Scoped native
endpoint keys and explicit compound collection phases preserve identity/direction.
Fake conformance and protocol excerpts are not account/tier-wide live evidence.

## Beads

See [pinned topology, settings, and evidence](issue-beads.md). Embedded mode and
explicit external SQL-server settings are admitted with safe existing configuration;
unverified auto-spawning proxy topology is refused before launch. No ancestor,
dotenv, prefix-route, implicit contributor routing, install/init/migration/server-start,
login, repository Git, or harness-setup path is supplied. Writes require an already
current version marker and strict existing-store/target reads. Native JSON mutation
responses—not matching current fields—supply attribution. Native Dolt storage
commits are distinct from repository Git commits/pushes.

Native statuses include custom states; one scalar assignee and native label
set/add/remove are supported. Comments use native string IDs. Dependency endpoints
preserve blocks/related/parent-child distinctions with scoped native edge keys;
unsupported native kinds/external targets are not reclassified. List/search limits
without native offset support produce explicit incompleteness rather than invented
continuation. SDK read/write calls do not add claims, ready-task selection,
heartbeats, forced transfers, auto-continue/claim-next, or ownership guarantees.

The embedding still supplies tracked descendant containment. It is not an OS
filesystem/network sandbox, and independently controlled native configuration,
backing services, storage maintenance, and users' actions remain trust boundaries.
No account/topology-wide live compatibility claim follows from fake conformance.

## Backlog.md

See the [full version/settings/mutation-evidence guide](issue-backlog-md.md).

| Surface | Support / differences |
| --- | --- |
| List/search/get | Native JSON v1; bounded explicit windows and query-bound cursors |
| Metadata | Configured state/label names; native field schema; no fabricated user roster |
| Create/update | Title/description, native label set/add/remove, assignee set/clear |
| State changes | Exact configured native name; no universal completion mapping |
| Comments | Native append-only indices and optional author labels; reserved markers refused |
| Relationships | Direct blocked-by and parent reads only; native field-slot IDs, not edge UUIDs |
| Relationship writes | Unsupported: native whole-list replacement cannot implement incremental operations safely |
| Mutation recovery | Pinned native acknowledgement plus required JSON verification; no automatic replay |

Users provision the exact tool and an already migrated safe existing store. ADM
refuses auto-commit/remote-operation modes and unsafe global status hooks, does not
rewrite settings or initialize/migrate drafts, and never installs or logs in.
Native tool internals, mutable configuration, per-task hooks, and independent
editors are explicit trust boundaries; tracked processes are not a filesystem or
network sandbox and cannot establish distributed ownership/exactly-once effects.

Construction is explicit library composition, not an `adm issue`/command node or
harness wrapper:

```rust,ignore
let native = Arc::new(NativeProcessPort::new(
    &frozen_connection,
    selected_project_dir, // embedding-selected capability
    explicit_environment,
    Some(embedding_process_scope), // required tracked-descendant service
    ProcessLimits::default(),
)?);
let adapter: Arc<dyn TrackerAdapter> = Arc::new(BacklogMdAdapter::new(native)?);
let integrations = Arc::new(TrackerIntegrations::new(
    BTreeMap::from([(name, (frozen_connection, adapter))]),
    IntegrationLimits::default(),
)?);
let execution = IssueExecutionMux::new(integrations, optional_existing_delegate);
```

The embedding supplies the process-scope implementation; no OS containment manager
or live registry is silently selected. [Shared budgets/classification](issue-provider-safety.md)
and [native transport limits](issue-native-process.md) still apply. The user
configures their harness independently: no tracker MCP/tool/authentication setup,
agent completion hook, automatic issue closure/comment, or ownership service is added.

The default conformance tests need no installed tool and use fake credentials/scopes.
Optional sandbox smoke evidence, if separately authorized later, must be recorded
apart from these fixture results.
