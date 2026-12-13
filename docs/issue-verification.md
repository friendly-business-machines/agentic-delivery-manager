# Issue integration verification and evidence

Change: `add-issue-tracker-integrations`. Implementation is isolated in
`.worktrees/issue-tracker-integration` on `feat/issue-tracker-integration`.
This record does not authorize archival or claim production readiness.

**Rebase integration:** The original implementation checkpoints below preceded
execution-adapter integration. The user subsequently approved keeping main's
explicit store-v1 migration requirement before execution, while retaining exact
frozen factory/header bytes and read-only inspection. Frozen header and enclosing
store versions are independent; all new writable stores use store format 2.
See the archived change's `rebase-integration.md` for the approved reconciliation
and current combined-suite evidence; its results supersede historical claims of
migration-free legacy execution. No automatic migration, data deletion or run
recreation is performed.

## Evidence levels

| Evidence | What passed / what it does not establish |
| --- | --- |
| Pinned upstream protocol sources | Immutable versions, selected exact schemas/source, digests and licenses accompany each provider fixture. Downloading source is not testing an installed CLI or live provider. |
| Fake native/HTTP conformance | All six providers run the same basic native lifecycle suite, with actual adapters and typed native IDs/statuses. No installed tools, account credentials, or remote issue effects. |
| Integrated fake runner | Frozen named scopes, direct dispatch, fake agent branches, credential resolution/rotation, redacted artifacts, all outcomes, and durable recovery. Fake agent success does not demonstrate real harness tool access. |
| Loopback TLS / bounded transports | Local TLS, origin/credential restrictions, streaming limits, deadlines, cancellation, and explicit process-scope contracts. Not public-host compatibility, a remote ownership fence, or an implemented OS containment backend. |
| Installed-tool / sandbox / live smoke | **Not run.** No explicitly opted-in live account, CLI installation, server topology, permission tier, or external process-scope service was verified. No skipped live check is counted as passed. |

## Executable acceptance

- All-six basic lifecycle: `tests/issue_provider_contracts.rs::all_six_requested_providers_pass_one_fake_only_native_lifecycle_suite_without_tools_or_live_accounts`.
  Each provider also runs independently. The shared fixture reads capabilities and
  metadata, lists empty/nonempty results, searches, gets, creates, updates title
  and description, and performs an **explicit** native state change. Provider-wide
  unsupported placeholders fail this fixture.
- Same native issue number across named scopes, captured destinations despite
  edited manifests/Python, credential rotation checked at the transport boundary,
  redaction through artifact publication, factory-owned empty routing, and fake Pi
  branches: `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes`.
- A native comment POST may have started before its deadline. No failure route,
  automatic repost, or clean-stop claim after restart:
  `tests/issue_acceptance.rs::timed_out_native_comment_stays_reconciliation_required_and_never_routes_failed_or_reposts_on_restart`.
- Every definitive outcome, including collection `empty`, routes once:
  `tests/issue_runner.rs::issue_only_workflow_dispatches_directly_and_routes_every_definitive_outcome_once`.
- Mixed issue/command/agent capacity:
  `tests/issue_scheduling.rs::mixed_issue_command_and_agent_branches_share_one_global_capacity_bound_without_dropping_work`.
- Preparation/send/result/artifact/completion interruption matrix:
  `tests/issue_publication.rs::uninterrupted_and_restarted_graph_traces_match_across_preparation_send_result_artifact_and_completion`.
- Publication failure/lost acknowledgement replays only local work:
  `tests/issue_publication.rs::publication_failure_or_lost_filesystem_ack_preserves_create_result_and_replays_only_local_work`.
- Reconciliation result and provenance commit atomically:
  `tests/issue_reconciliation.rs::result_and_reconciliation_provenance_commit_atomically_at_all_fault_boundaries`.
- All 65 scenarios across five deltas resolve to executable tests; lookup requires
  this active change or its unique dated archive, never unrelated main specs:
  `tests/issue_documentation.rs::issue_checklist_matches_every_delta_scenario_without_claiming_planned_work_passed` and
  `tests/issue_documentation.rs::issue_inventory_resolves_its_active_change_or_unique_archive_not_unrelated_specs`.

See the [complete scenario inventory](issue-scenario-coverage.md). Genuine
version-1 fixtures retain original canonical bytes, fingerprints, SQLite history,
pending questions, and no-repeat restart behavior; they were generated using the
original committed implementation, not the new serializer.

## Verification corrections

The initial review found C1 (GitLab description quick actions), W1 (lossy
Backlog.md comment normalization), and W2 (a Beads scenario linked to a Backlog.md
test). The user authorized fixes without relaxing the requirements. All three
are now corrected, with checked-in fake regressions:

- `tests/issue_gitlab_writes.rs::gitlab_create_description_quick_actions_reject_before_http_without_partial_field_writes`
- `tests/issue_gitlab_writes.rs::gitlab_update_description_quick_actions_reject_before_http_without_partial_field_writes`
- `tests/issue_gitlab_writes.rs::gitlab_safe_literal_descriptions_are_not_escaped_or_rewritten_for_create_or_update`
- `tests/issue_backlog_comments.rs::backlog_comments_changed_by_native_normalization_reject_before_task_reads_or_mutation`
- `tests/issue_backlog_comments.rs::backlog_faithful_comment_markdown_retains_interior_indentation_newlines_and_hard_breaks`
- `tests/issue_beads_reads.rs::beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback`

The GitLab and Backlog.md rejection regressions failed before their respective
fixes and pass afterward. Unsafe descriptions make zero HTTP calls; lossy comments
perform no task read/write (the existing version preflight remains). Safe literal
text is not escaped or rewritten. Beads tests both missing-tool and unavailable
prestarted-server paths with exact read-only argv and unchanged configuration.
The scenario inventory now requires Beads-specific evidence for that scenario.

See the active change's `verification-report.md` for the retained initial findings
and correction assessment. GitLab project defaults/templates remain server-owned
native behavior, distinct from preflight of caller-supplied description text.

## Native support boundaries

The [support matrix](issue-provider-support.md) and six provider guides describe
native restrictions; optional capability support is not a permission guarantee.
In particular:

- Backlog.md requires already-safe/migrated configuration; incremental relation
  writes cannot be represented safely and are unsupported.
- Beads supports explicitly safe embedded/external-server configurations; proxied
  mode refuses because no verified fail-closed no-spawn contract is available.
- GitHub uses the exact versioned REST baseline; optional dependency/sub-issue
  evidence does not prove host-wide availability or write permission.
- Linear preserves custom state UUIDs, GraphQL errors, native relation direction,
  and parent semantics. Duplicate merge/unmerge is not an ordinary related link.
- GitLab preserves project path/ID, IID/global ID, native notes and links. Quick
  action note lines refuse; attributable link writes require the observed native
  acknowledgement baseline. Partial native writes can remain uncertain.
- Gitea requires stable numeric 1.24.x. Native PATCH/DELETE acknowledgement quirks,
  nonexhaustive dependency pagination, PR exclusion and label validation follow
  pinned source, not assumptions from superficially similar GitHub endpoints.

Native callbacks, mutable local configuration, caches/internal Dolt bookkeeping,
independent editors, remote automation and feature rollout remain trust boundaries.
Preflight checks are not remote compare-and-swap or distributed fencing. Matching
current fields, a plausible artifact, a local lock, or missing process handles is
not execution proof. Explicit reconciliation trusts an embedding-authorized
completion/quiescence attestation; it is not remote verification or authenticated
operator identity. No exactly-once external-effects promise is made.

No automatic task selection, claims, closure, progress comments, synchronization,
merge endpoint, or agent tool/MCP configuration is added. The user supplies harness
tools, permissions, authentication and configuration. The native-process scope is
an explicit embedding responsibility, without a PID-only/uncontained fallback.
The CLI remains offline validation, not `adm run` or `adm issue`.

## Validation record

The post-correction implementation gate passed **425 tests including doctests** with
`cargo test`; `cargo test --all-targets` also passed. Every command below passed:
formatting, strict Clippy, the fake library example and its test, both offline
factory validators, strict active-change validation, strict main-spec validation
(**4 main specs**), and the diff whitespace check. No live smoke checks were run.
Primary-checkout roadmap/proposal file hashes remained unchanged during the final
gate. This is automated implementation verification, not independent review or
live operational acceptance.

Reproduction commands:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --all-targets
cargo run --example issue-runner
cargo test --example issue-runner
cargo run -- factory validate --project examples/proposal-factory
cargo run -- factory validate --project examples/issue-workflow
openspec validate add-issue-tracker-integrations --strict
openspec validate --specs --strict --no-interactive
git diff --check
```

The existing version-1 example fingerprint remains
`f07b2230a491c84e47cec233b64dfe8e43ca18711d41cb2c504fa5592f54b9d8`;
the version-2 issue example remains
`727e8c3a01ec9b9164f67b01b3224b3ee36c89018bb3a983aa40b9f78e5f6927`.
No changes are archived or committed by these checks. Unrelated primary-checkout
roadmap edits and the execution-adapters proposal are not implementation inputs
and are not overwritten by this worktree's documentation changes.
