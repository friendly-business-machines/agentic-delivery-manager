# Execution adapter scenario coverage

This map owns the `add-execution-adapters` delta: **22 requirements / 65 scenarios**
(31 adapters, 21 Pi, 4 execution, 9 state). It resolves the active change or its
unique dated archive, never future main specs. Each scenario has exactly one row;
multiple executable tests may support it. References name `test-file::test` (or
`test-file::module::test` for nested tests).

Linux process coverage uses credential-free Rust protocol/command children and an
explicit reviewed no-fork/no-tools pidfd scope. Unix resource/session coverage is
host-dependent; unsupported hosts fail live preflight, not gain inferred support.
Static mapping coverage is not proof that platform-gated tests ran on another host.
Neither constructed fixtures nor this map certify an installed Pi deployment.
Real Pi/model smoke is a separately authorized experiment, not deterministic
acceptance: two subscription-backed completions were observed, cancellation remains
inconclusive: **deployment uncertified**. Three original prompt admissions
used the approved allowance; further calls require renewed authorization.

The integrated comparison checks original frame digests, logical identities,
contexts/lineages/sessions, joins, counters and measured runtime at six replacement
boundaries. Native instances and launch bindings are verified within each run;
private temporary paths/PIDs are not equated between separate runs. Crash-tail
uncertainty is asserted separately. The 27-case cross-store matrix covers all
before/during/lost-ack combinations of native completion, runner receipt and adapter
acknowledgement; stop-proof faults and bounded shutdown have independent tests.

The OAuth module's executable unit regression
`adapters::pi::oauth::tests::retained_source_parent_cannot_be_redirected_by_parent_or_ancestor_replacement`
controls the exact parent-resolved/file-not-opened race window. It checks both direct
parent and earlier-ancestor swaps, while the public-provider test below checks
static ancestor symlinks and rejected `..` paths. These use synthetic credentials
only, not a timing-dependent test against the operator's login.

The archived runner's [55-scenario map](runner-scenario-coverage.md) and six-boundary
fake trace remain independently enforced, not repointed to this change.

| Capability | Scenario | Executable tests |
| --- | --- | --- |
| adapters | Pending harness target | adapter_profiles::pending_harnesses_never_fall_back_to_a_registered_pi_driver |
| adapters | Fake use after live adapters exist | runner_execution::fake_agents_commands_and_selected_skill_scripts_have_no_delivery_side_effects |
| adapters | An unsupported later branch | adapter_preflight::unsupported_later_fork_branch_limit_or_runtime_handler_blocks_every_workflow_dispatch |
| adapters | Prerequisite changes after preflight | adapter_preflight::actual_executable_cwd_authority_or_protocol_changes_block_admission_after_successful_preflight |
| adapters | Changed context on reattachment | adapter_contracts::every_request_authority_change_is_refused_without_mutating_the_binding, adapter_preflight::frozen_request_changes_and_stale_epochs_cannot_reach_a_driver |
| adapters | Stale completion channel | runner_execution::running_operation_reattaches_original_visit_and_session_under_a_new_epoch, adapter_ledger::replacement_epochs_claim_the_same_payload_and_stale_writers_are_refused |
| adapters | Stale control across controller replacement | adapter_control_affinity::old_epoch_controls_are_rejected_before_fencing_a_new_owner_or_native_callbacks, adapter_control_affinity::verified_writer_epoch_fences_retained_cleanup_before_the_driver_cache_is_rebound |
| adapters | Delayed stop after continuation | adapter_control_affinity::owned_controls_cannot_follow_a_new_native_generation_even_in_the_same_epoch, pi_driver::explicit_resume_keeps_the_visit_and_old_stop_cannot_target_the_new_child |
| adapters | Valid result before settlement | pi_result::envelope_can_be_validated_early_but_requires_native_settlement_and_matching_scope_before_receipt, adapter_lifecycle::idle_native_turn_and_final_output_do_not_settle_active_descendants_or_autonomous_work |
| adapters | Generic success without an outcome | pi_result::absent_cached_streamed_generic_success_and_unsuccessful_native_messages_never_route |
| adapters | Foreign or undeclared result | pi_result::duplicates_unknown_keys_multiple_partial_fenced_and_prose_results_are_rejected_without_echo |
| adapters | Skill requests broader permissions | adapter_environment::skill_metadata_and_repository_requests_are_not_authority_inputs, adapter_skills::unix::only_frozen_bytes_are_used_after_sources_change_or_disappear_and_scripts_never_run |
| adapters | Approval cannot be obtained | pi_turn::truncated_error_deferred_tool_use_handled_and_foreign_events_never_supply_a_candidate, adapter_environment::changed_policy_model_tools_cwd_or_credential_authority_fail_before_resolver_callbacks |
| adapters | Output flood during a pause | command_driver::output_flood_is_bounded_and_administrative_stop_is_not_an_exit_outcome_or_retry, adapter_transport::simultaneous_stdout_stderr_pressure_stays_bounded_and_closes_responsively |
| adapters | Oversized protocol record | adapter_transport::malformed_oversized_duplicate_unmatched_and_truncated_streams_never_become_success |
| adapters | Prompt acceptance response is lost | pi_turn::uncertain_native_acceptance_is_durable_and_never_authorizes_another_initial_prompt, pi_sessions::lost_continuation_acceptance_is_retained_and_never_resubmitted |
| adapters | A PID has been reused | adapter_lifecycle::pid_generation_reuse_never_produces_quiescence_or_targets_the_replacement, pi_control::scope_or_process_generation_conflicts_are_refused_without_signaling_a_replacement |
| adapters | Proven pre-admission connection failure | adapter_recovery::transient_pre_admission_attempts_are_bounded_and_preserve_the_exact_binding |
| adapters | Work survives a turn response | adapter_lifecycle::idle_native_turn_and_final_output_do_not_settle_active_descendants_or_autonomous_work, pi_control::native_parent_exit_does_not_hide_active_managed_work |
| adapters | Interrupted work cannot resume | command_driver::a_replaced_controller_attaches_to_the_original_command_and_cannot_invoke_it_again, command_driver::output_flood_is_bounded_and_administrative_stop_is_not_an_exit_outcome_or_retry |
| adapters | Scope proof is unavailable on the host | adapter_lifecycle::missing_or_weak_scope_profiles_are_rejected_without_launching_anything, adapter_profiles::weak_or_unsupported_scope_profiles_cannot_supply_pause_proof |
| adapters | Shell metacharacters are ordinary arguments | command_driver::literal_argv_explicit_environment_cwd_and_argv_zero_survive_without_shell_expansion, command_driver::only_an_explicit_shell_interprets_a_script, command_driver::explicit_relative_and_empty_path_entries_preserve_cwd_resolution_and_shadowing |
| adapters | Command cannot launch | command_driver::definitive_exec_failure_is_one_launch_error_not_a_shell_fallback_or_retry |
| adapters | Real command exits | command_driver::actual_numeric_and_unsolicited_signal_exits_keep_mechanical_causes |
| adapters | Command dies from an external signal | command_driver::actual_numeric_and_unsolicited_signal_exits_keep_mechanical_causes, store_migration::new_v2_store_roundtrips_real_signal_facts_through_runner_history |
| adapters | Administrative cancellation of a command | command_driver::stop_exit_races_never_invent_an_administrative_nonzero_route, adapter_pressure::an_interrupted_command_releases_live_capacity_without_evicting_its_durable_evidence |
| adapters | Answer a restored question | human_gateway::pending_snapshot_is_committed_and_restores_the_original_question_without_another_store, human_gateway::answer_acknowledgement_requires_commit_and_lost_ack_recovers_sqlite_truth |
| adapters | Frontend disappears | human_gateway::eof_disconnect_and_absent_input_never_approve_and_a_sibling_can_still_finish |
| adapters | Duplicate or stale answer | human_gateway::stale_duplicate_wrong_run_visit_revision_and_undeclared_answers_cannot_answer_a_new_question |
| adapters | A new harness is only researched | adapter_profiles::research_inventory_is_not_registration_or_an_extra_cursor_target, adapter_profiles::pending_harnesses_never_fall_back_to_a_registered_pi_driver |
| adapters | Credential free acceptance | adapter_integration::real_pi_command_human_task_join_limit_traces_match_at_six_replacement_boundaries, adapter_pressure::a_mixed_fork_queues_ready_branches_without_exceeding_two_actual_children |
| pi | Accepted prompt is still running | pi_turn::lower_level_agent_end_does_not_settle_retry_compaction_tools_or_abort, pi_turn::agent_end_alone_and_handled_or_rejected_inputs_leave_business_work_unresolved |
| pi | Unsupported Pi profile | pi_profile::profile_refuses_unknown_versions_and_missing_settlement_resource_or_control_contracts, pi_profile::missing_native_controls_resources_or_identity_features_refuse_setup_before_any_prompt |
| pi | Out of order RPC responses | adapter_transport::replies_correlate_by_identity_not_submission_or_arrival_order |
| pi | Prompt file changes after freezing | factory_loading::snapshot_owns_prompt_and_skill_bytes_and_ignores_later_edits, pi_turn::frozen_prompt_is_literal_bounded_and_preserves_absent_proposal_task_without_guessing |
| pi | Pi requests another node | pi_result::duplicates_unknown_keys_multiple_partial_fenced_and_prose_results_are_rejected_without_echo |
| pi | Ambient skill must not leak | pi_inventory::ambient_user_project_package_extensions_and_templates_are_not_silently_filtered, pi_inventory::duplicate_shadowed_unexpected_and_missing_names_or_paths_block_before_prompting |
| pi | No skills selected | pi_inventory::exact_cli_inventory_matches_frozen_names_and_paths_without_loading_anything, adapter_skills::unix::empty_selection_stays_empty_and_exact_verified_reuse_does_not_recreate_resources |
| pi | Frozen supporting files | adapter_skills::unix::only_frozen_bytes_are_used_after_sources_change_or_disappear_and_scripts_never_run |
| pi | Materialized path escapes | adapter_skills::unix::file_and_directory_symlink_replacement_never_escape_or_reuse_matching_outside_bytes, adapter_skills::unix::invalid_paths_file_directory_collisions_and_excessive_storage_fail_before_output_creation |
| pi | Host configuration contains executable extensions | pi_profile::explicit_flags_disable_ambient_resources_and_never_put_credentials_or_prompts_in_argv, adapter_environment::executable_customization_ambient_overrides_case_collisions_and_key_shadowing_are_refused |
| pi | Credentials are unavailable | adapter_environment::missing_empty_expired_or_failed_credentials_never_trigger_login_or_leak_provider_text, adapter_preflight::credential_readiness_layer_blocks_all_preflight_before_host_probes_or_driver_calls |
| pi | Approved subscription credential reuse | pi_oauth::explicit_subscription_lease_filters_other_credentials_and_never_modifies_the_login, pi_oauth::low_oauth_profile_materializes_only_access_enforces_policy_and_scrubs_at_host_close, pi_oauth::subscription_source_rejects_symlinks_in_every_ancestor_without_modifying_sources |
| pi | Expiring subscription access lease | pi_oauth::expired_malformed_public_symlink_and_hardlinked_sources_fail_without_refresh |
| pi | Required low thinking is not honored | pi_profile::ignored_low_thinking_is_refused_before_any_workflow_prompt, pi_profile::subscription_profile_binds_low_thinking_and_refuses_tools_or_other_providers |
| pi | Parallel task sessions | pi_sessions::fresh_visits_and_parallel_tasks_or_lineages_have_distinct_native_sessions |
| pi | Sequential task reuse | pi_sessions::sequential_task_reuse_preserves_owned_identity_file_prefix_and_private_configuration, adapter_pressure::many_sequential_reusable_visits_reap_idle_pipes_and_reuse_one_logical_session |
| pi | Native session exists after an uncertain crash | pi_sessions::surviving_session_files_preserve_interrupted_binding_but_never_authorize_completion_or_replay, pi_sessions::native_exit_and_a_valid_owned_header_do_not_prove_pi_continuation |
| pi | Queued follow-up during pause | pi_turn::a_stop_control_overtakes_an_actually_queued_prompt_without_leaving_future_admission, pi_control::cancellation_closes_input_before_polling_and_uses_each_native_control |
| pi | Client cancellation precedes backend stop | pi_control::dropping_a_stalled_native_inspector_keeps_original_key_stop_authority_and_descendant_proof |
| pi | Proven suspended visit resumes | pi_sessions::an_explicit_continuation_preserves_identity_and_never_replays_initial_input, pi_driver::explicit_resume_keeps_the_visit_and_old_stop_cannot_target_the_new_child |
| pi | Reconciliation is not resume | pi_control::repeated_writer_replacement_only_rechecks_paused_native_bindings_without_new_work, adapter_integration::real_pi_command_human_task_join_limit_traces_match_at_six_replacement_boundaries |
| execution | Execution capacity is bounded | adapter_pressure::a_mixed_fork_queues_ready_branches_without_exceeding_two_actual_children, runner_execution::bounded_capacity_remains_responsive_and_round_robin_prevents_branch_starvation |
| execution | Fakes cannot launch delivery side effects | runner_execution::fake_agents_commands_and_selected_skill_scripts_have_no_delivery_side_effects |
| execution | Explicit live execution remains bounded | adapter_integration::real_pi_command_human_task_join_limit_traces_match_at_six_replacement_boundaries, adapter_pressure::a_noncontinuable_stopped_pi_pipe_cannot_consume_the_runtime_handlers_only_slot |
| execution | Validation with live adapters installed | adapter_inert::live_configuration_exists_but_factory_cli_loading_and_read_only_inspection_remain_inert |
| state | Crash after admission but before acceptance is known | adapter_ledger::faults_before_during_and_after_admission_never_authorize_a_second_attempt, adapter_ledger::native_acceptance_faults_retain_only_committed_identity_and_require_reinspection |
| state | Crash before any adapter admission | adapter_integration::real_pi_command_human_task_join_limit_traces_match_at_six_replacement_boundaries, adapter_ledger::admission_records_survive_reopen_without_inventing_current_running_or_never_started_proof |
| state | Completion exists before runner acknowledgement | adapter_fault_matrix::all_twenty_seven_native_runner_and_ack_commit_fault_combinations_preserve_one_receipt, adapter_receipts::unacknowledged_completion_survives_journal_worker_replacement |
| state | Journal is missing or cannot commit | adapter_journal::reopening_missing_evidence_never_creates_a_replacement_journal, adapter_journal::corrupt_incompatible_and_foreign_journals_fail_closed, adapter_lifecycle::quiescence_commit_faults_retain_stop_authority_without_allowing_late_completion |
| state | Native identity changes | adapter_ledger::native_pid_session_and_scope_replacement_is_not_silent_attachment, pi_sessions::copied_symlink_hardlink_executable_and_public_session_files_are_refused |
| state | Authority changes on restart | adapter_environment::changed_policy_model_tools_cwd_or_credential_authority_fail_before_resolver_callbacks, adapter_contracts::launch_digest_binds_model_policy_cwd_binary_credentials_and_environment_references |
| state | Inspect a legacy numeric command receipt | store_migration::genuine_legacy_fixture_is_inspectable_without_migration_or_adapter_creation |
| state | Upgrade fails during a transaction | store_migration::migration_faults_leave_one_complete_version_and_no_logical_progress_change |
| state | Older software opens a newer format | store_migration::legacy_reader_gate_accepts_genuine_v1_and_refuses_v2_without_downgrade |
