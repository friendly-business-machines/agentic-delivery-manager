# Issue integration scenario checklist

This inventory belongs to OpenSpec change `add-issue-tracker-integrations` and its
unique dated archive. It must not silently switch to later main-spec revisions.
`tests/issue_documentation.rs` verifies the scenario inventory and archive lookup.

All 65 scenarios across the five delta files now name executable tests.
**Planned rows are not passing implementation coverage.** The completed inventory
test rejects planned rows and requires real test attributes, not merely a helper
function name. Archive lookup remains tied to this change's unique dated archive.
Native/provider smoke evidence is separate from fake contract/runner tests; none
of these mappings claims installed-tool or live-account compatibility.

Current foundation checks also live in `tests/issue_contracts.rs`,
`tests/issue_wire_versions.rs`, and `tests/issue_legacy_fixtures.rs`; these do not
claim that any provider is implemented.

| Capability | Scenario | State | Evidence or planned location |
| --- | --- | --- | --- |
| delivery-execution | First-class issue step runs without command adapters | verified | `tests/issue_runner.rs::issue_only_workflow_dispatches_directly_and_routes_every_definitive_outcome_once` |
| delivery-execution | Parallel issue calls respect capacity | verified | `tests/issue_scheduling.rs::a_durable_result_holds_its_capacity_slot_through_pending_artifact_publication` |
| delivery-execution | Parallel task targets are isolated | verified | `tests/issue_bindings.rs::parallel_opaque_task_targets_are_isolated_and_captured_once_per_visit` |
| delivery-execution | No task-selection policy is installed | verified | `tests/issue_bindings.rs::query_results_never_select_a_task_or_supply_its_native_binding` |
| delivery-execution | Request file changes during execution | verified | `tests/issue_files.rs::file_edit_or_disappearance_after_preparation_cannot_change_recovered_request_or_trigger_a_reread` |
| delivery-execution | Runtime request file escapes containment | verified | `tests/issue_files.rs::symlinks_even_contained_ones_and_fifos_never_become_request_files` |
| delivery-execution | Duplicate issue result | verified | `tests/issue_publication.rs::uninterrupted_and_restarted_graph_traces_match_across_preparation_send_result_artifact_and_completion` |
| delivery-execution | Artifact publication fails after a successful create | verified | `tests/issue_publication.rs::publication_failure_or_lost_filesystem_ack_preserves_create_result_and_replays_only_local_work` |
| delivery-execution | Timeout after a comment may have been accepted | verified | `tests/issue_acceptance.rs::timed_out_native_comment_stays_reconciliation_required_and_never_routes_failed_or_reposts_on_restart` |
| delivery-execution | Cancellation cannot establish remote quiescence | verified | `tests/issue_scheduling.rs::cancellation_delay_is_charged_and_local_cancellation_never_proves_remote_quiescence` |
| delivery-execution | Execution capacity is bounded | verified | `tests/issue_scheduling.rs::mixed_issue_command_and_agent_branches_share_one_global_capacity_bound_without_dropping_work` |
| delivery-execution | Fakes cannot launch delivery side effects | verified | `tests/runner_execution.rs::fake_agents_commands_and_selected_skill_scripts_have_no_delivery_side_effects` |
| delivery-execution | Fake issue execution has no live fallback | verified | `tests/issue_runner.rs::issue_only_workflow_dispatches_directly_and_routes_every_definitive_outcome_once` |
| factory-configuration | Two explicit tracker connections | verified | `tests/issue_cli.rs::multiple_named_trackers_resolve_to_their_declared_issue_nodes_without_live_bindings` |
| factory-configuration | Unknown connection | verified | `tests/issue_definitions.rs::tracker_operation_and_native_reference_mismatches_have_source_aware_errors` |
| factory-configuration | Endpoint changes after freezing | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| factory-configuration | Runtime credential rotation | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| factory-configuration | Tracker infrastructure is unavailable | verified | `tests/issue_cli.rs::issue_factory_validation_has_no_process_network_or_state_side_effects` |
| factory-configuration | Unsupported optional feature is a workflow concern | verified | `tests/issue_definitions.rs::known_optional_features_can_remain_in_an_offline_graph_without_live_capability_probes` |
| factory-configuration | Existing factory without tracker settings | verified | `tests/issue_configuration.rs::old_factories_remain_valid_and_version_one_rejects_tracker_settings_even_if_empty` |
| factory-configuration | Load without a file registry | verified | `tests/issue_configuration.rs::all_six_named_connections_load_offline_without_tools_credentials_or_stores` |
| factory-configuration | Unsupported version | verified | `tests/issue_configuration.rs::missing_mistyped_or_unsupported_manifest_version_fails_before_workflow_python_is_evaluated` |
| issue-tracker-operations | Execute against each requested tracker | verified | `tests/issue_provider_contracts.rs::all_six_requested_providers_pass_one_fake_only_native_lifecycle_suite_without_tools_or_live_accounts` |
| issue-tracker-operations | Unsupported optional operation | verified | `tests/issue_gitea_comments.rs::gitea_disabled_dependency_api_and_unavailable_related_parent_kinds_never_use_comment_or_label_emulation` |
| issue-tracker-operations | Same issue number in different repositories | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| issue-tracker-operations | Unbound task identity | verified | `tests/issue_bindings.rs::query_results_never_select_a_task_or_supply_its_native_binding` |
| issue-tracker-operations | Custom Linear state | verified | `tests/issue_provider_contracts.rs::linear_passes_the_same_shared_basic_fixture_with_native_custom_state_uuids_and_no_mcp_harness_configuration` |
| issue-tracker-operations | Update preserves unspecified values | verified | `tests/issue_backlog_writes.rs::title_only_backlog_update_omits_every_other_patch_and_preserves_native_fields` |
| issue-tracker-operations | More matches remain | verified | `tests/issue_backlog_reads.rs::backlog_window_cursors_bind_filters_and_preserve_more_versus_complete` |
| issue-tracker-operations | Empty page is not delivery completion | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| issue-tracker-operations | Post a review finding | verified | `tests/issue_backlog_comments.rs::comment_add_uses_native_comment_append_not_description_or_notes_and_verifies_the_new_index` |
| issue-tracker-operations | Reserved local comment delimiter | verified | `tests/issue_backlog_comments.rs::every_native_reserved_comment_marker_or_delimiter_rejects_before_the_mutation` |
| issue-tracker-operations | Blocking direction is preserved | verified | `tests/issue_beads_comments.rs::beads_dependency_mutations_preserve_blocking_direction_parent_and_related_native_types` |
| issue-tracker-operations | Native operation only replaces dependencies | verified | `tests/issue_backlog_comments.rs::replacing_a_native_dependency_list_is_never_disguised_as_incremental_add_or_remove` |
| issue-tracker-operations | Self-hosted endpoint lacks an optional API | verified | `tests/issue_github_comments.rs::github_absent_optional_endpoints_or_parent_permissions_are_not_false_empty_and_related_is_not_emulated` |
| issue-tracker-operations | Permission denial is not absence | verified | `tests/issue_provider_safety.rs::http_rejections_preserve_categories_redact_echoes_and_never_invent_empty_results` |
| issue-tracker-operations | Credential is unavailable | verified | `tests/issue_runner.rs::missing_credentials_becomes_a_local_rejection_before_any_send_or_native_call` |
| issue-tracker-operations | Provider echoes a credential | verified | `tests/issue_runner.rs::issue_only_workflow_dispatches_directly_and_routes_every_definitive_outcome_once` |
| issue-tracker-operations | Redirect to another host | verified | `tests/issue_http.rs::loopback_redirect_does_not_contact_another_listener_or_forward_authorization` |
| issue-tracker-operations | Hostile issue text | verified | `tests/issue_process.rs::argv_cwd_closed_stdin_and_minimal_environment_are_explicit_and_user_text_never_adds_arguments` |
| issue-tracker-operations | Transport limit is exceeded | verified | `tests/issue_process.rs::stdout_stderr_and_argument_bounds_are_finite_and_stream_failures_cannot_claim_nonexecution` |
| issue-tracker-operations | Local tool or server is missing | verified | `tests/issue_beads_reads.rs::beads_missing_tool_or_prestarted_server_fails_without_install_init_start_or_fallback` |
| issue-tracker-operations | Successful workflow has no completion operation | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| issue-tracker-operations | Configured connection without harness tools | verified | `tests/issue_acceptance.rs::native_named_connections_keep_same_issue_numbers_frozen_destinations_rotated_credentials_and_factory_owned_empty_routes` |
| issue-tracker-operations | Default integration suite | verified | `tests/issue_provider_contracts.rs::all_six_requested_providers_pass_one_fake_only_native_lifecycle_suite_without_tools_or_live_accounts` |
| local-run-state | Reopen a legacy run | verified | `tests/issue_legacy_fixtures.rs::original_interrupted_run_resumes_without_repeating_completed_work` |
| local-run-state | Crash before the send boundary | verified | `tests/issue_files.rs::file_edit_or_disappearance_after_preparation_cannot_change_recovered_request_or_trigger_a_reread` |
| local-run-state | Crash immediately after the send boundary | verified | `tests/issue_publication.rs::a_valid_looking_artifact_alone_never_proves_a_released_create_executed` |
| local-run-state | Restart after result persistence | verified | `tests/issue_publication.rs::result_publication_and_completion_commit_faults_never_repeat_create_or_advance_twice` |
| local-run-state | Conflicting result for one operation | verified | `tests/issue_result_store.rs::saved_create_result_precedes_publication_and_completion_and_duplicates_never_advance_twice` |
| local-run-state | Matching issue title is not proof of create completion | verified | `tests/issue_reconciliation.rs::offline_inspection_discloses_uncertainty_and_matching_title_never_authorizes_replay` |
| local-run-state | Explicit completion evidence | verified | `tests/issue_reconciliation.rs::explicit_guarded_attestation_retains_provenance_without_reevaluating_or_changing_request` |
| local-run-state | Inspect an uncertain operation offline | verified | `tests/issue_reconciliation.rs::offline_inspection_discloses_uncertainty_and_matching_title_never_authorizes_replay` |
| workflow-definition | Direct tracker operation in a graph | verified | `tests/issue_definitions.rs::every_issue_builder_constructs_owned_inert_nodes_not_commands_or_callbacks` |
| workflow-definition | Issue operations in version 1 | verified | `tests/issue_definitions.rs::version_one_issue_nodes_and_cross_version_frozen_payloads_are_rejected` |
| workflow-definition | Dynamic request-file data | verified | `tests/issue_definitions.rs::runtime_input_files_and_context_selectors_are_declared_not_opened_or_selected` |
| workflow-definition | Task selector in proposal context | verified | `tests/issue_definitions.rs::operation_specific_shapes_reject_unknown_fields_wrong_types_and_output_expressions` |
| workflow-definition | General output expression is rejected | verified | `tests/issue_definitions.rs::operation_specific_shapes_reject_unknown_fields_wrong_types_and_output_expressions` |
| workflow-definition | Capability-specific workflow branch | verified | `tests/issue_definitions.rs::every_fixed_outcome_needs_one_route_and_unknown_completions_have_no_fallback` |
| workflow-definition | Missing issue outcome route | verified | `tests/issue_definitions.rs::every_fixed_outcome_needs_one_route_and_unknown_completions_have_no_fallback` |
| workflow-definition | Uncertain write has no automatic failure route | verified | `tests/issue_runner.rs::uncertain_fake_issue_never_routes_retries_or_claims_a_quiescent_pause` |
| workflow-definition | Agent reads a query result | verified | `tests/issue_publication.rs::a_query_receipt_is_published_before_its_agent_successor_starts` |
| workflow-definition | Artifact path escapes the workspace | verified | `tests/issue_publication.rs::publication_refuses_ancestor_destination_and_reservation_symlinks_without_outside_writes` |
| workflow-definition | Factory-defined delivery endpoint | verified | `tests/issue_definitions.rs::factory_owns_its_terminal_without_injected_merge_issue_closure_or_recovery_entrypoint` |
| workflow-definition | No hidden recovery workflow | verified | `tests/issue_definitions.rs::factory_owns_its_terminal_without_injected_merge_issue_closure_or_recovery_entrypoint` |
