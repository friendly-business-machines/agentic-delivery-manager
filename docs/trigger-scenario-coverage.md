# Workflow-trigger scenario coverage

All 40 delta scenarios have executable checks. `tests/trigger_coverage.rs` checks
scenario membership and test references, including after the change is archived.
This maps behavior; it does not certify live accounts or provider-side ownership.

## Executable references

| ID | Test |
| --- | --- |
| D1 | `tests/trigger_definitions.rs::explicit_manual_issue_and_shared_connections_are_inert_and_workflow_local` |
| D2 | `tests/trigger_definitions.rs::version_boundaries_and_expression_size_fail_closed` |
| D3 | `tests/trigger_definitions.rs::missing_empty_duplicate_unknown_and_malformed_triggers_fail_with_source` |
| D4 | `tests/trigger_definitions.rs::version_three_factory_header_store_roundtrip_and_legacy_api_preservation` |
| D5 | `tests/trigger_definitions.rs::project_and_workflow_settings_inherit_and_fingerprint_without_runtime_reads` |
| D6 | `tests/trigger_definitions.rs::legacy_snapshots_reject_even_empty_or_null_trigger_extensions` |
| L1 | `tests/issue_legacy_fixtures.rs::original_factory_and_header_keep_their_canonical_bytes_and_fingerprints` |
| CLI1 | `tests/issue_cli.rs::issue_factory_validation_has_no_process_network_or_state_side_effects` |
| S1 | `tests/trigger_discovery.rs::grouped_and_or_uses_intersection_union_and_one_match_for_both_alternatives` |
| S2 | `tests/trigger_discovery.rs::later_pages_are_carried_across_bounded_turns_and_id_metadata_does_not_duplicate_matches` |
| S3 | `tests/trigger_discovery.rs::incomplete_failed_unsupported_cross_scope_and_repeated_cursors_never_produce_false_empty_matches` |
| S4 | `tests/trigger_discovery.rs::scan_limits_are_real_and_a_failed_trigger_does_not_poison_an_independent_scan` |
| S5 | `tests/trigger_discovery.rs::foreground_turns_are_fair_and_failure_backoff_does_not_block_another_trigger` |
| S6 | `tests/trigger_discovery.rs::stop_fences_late_poll_results_before_they_can_become_observations` |
| S7 | `tests/trigger_discovery.rs::timed_out_read_is_cancelled_and_not_interpreted_as_a_nonmatch` |
| O1 | `tests/trigger_observations.rs::default_startup_and_restart_ignore_existing_backlog_including_downtime_matches` |
| O2 | `tests/trigger_observations.rs::new_matches_do_not_depend_on_creation_date_and_constant_positive_state_does_not_repeat` |
| O3 | `tests/trigger_observations.rs::observed_reentry_is_allowed_by_default_and_can_be_disabled_in_workflow_settings` |
| O4 | `tests/trigger_observations.rs::capacity_and_unknown_reads_cannot_consume_or_reset_observed_state` |
| O5 | `tests/trigger_observations.rs::a_backlog_larger_than_pending_capacity_is_admitted_in_bounded_batches` |
| C1 | `tests/trigger_catalog.rs::catalog_epoch_backlog_reentry_and_manual_invocation_have_no_issue_history_exclusion` |
| C2 | `tests/trigger_catalog.rs::acceptance_failures_preserve_atomic_observations_and_stable_accepted_activation_identity` |
| C3 | `tests/trigger_catalog.rs::startup_recovers_each_publication_boundary_without_replacement_runs` |
| C4 | `tests/trigger_catalog.rs::ready_store_loss_mismatch_corruption_and_missing_catalog_never_initialize_replacement_work` |
| C5 | `tests/trigger_catalog.rs::pending_capacity_does_not_consume_new_matches_and_terminal_evidence_releases_capacity` |
| C6 | `tests/support/trigger_catalog_faults.rs::inspection_reports_effective_settings_observations_and_blocks_without_resolving_credentials` |
| C7 | `tests/support/trigger_catalog_faults.rs::partial_attributed_staging_can_be_rebuilt_but_changed_published_input_is_refused` |
| C8 | `tests/support/trigger_catalog_faults.rs::catalog_symlink_or_nonprivate_roots_are_not_opened_as_fresh_history` |
| C9 | `tests/support/trigger_review_regressions.rs::offline_run_inspection_exposes_missing_mismatched_and_corrupt_recovery_blocks` |
| C10 | `tests/support/trigger_review_regressions.rs::manual_retry_survives_changed_or_removed_declarations` |
| C11 | `tests/support/trigger_review_regressions.rs::stop_fence_rejects_completed_observations_and_new_manual_invocations` |
| I1 | `tests/trigger_inputs.rs::explicit_starting_issue_selection_preserves_either_tracker_without_business_role_inference` |
| I2 | `tests/trigger_inputs.rs::manual_start_without_required_issue_input_waits_without_guessing_or_calling_a_provider` |
| F1 | `tests/trigger_foreground.rs::partial_execution_recovery_preserves_human_wait_progress_input_and_administrative_hold` |
| F2 | `tests/trigger_foreground.rs::real_builder_fake_transport_example_covers_both_trackers_backlog_new_matches_and_reentry` |
| F3 | `tests/trigger_foreground.rs::failed_startup_discovery_and_saturation_are_inspectable_without_consuming_matches` |
| F4 | `tests/trigger_foreground.rs::author_defined_branches_decide_initial_and_subsequent_work_without_a_special_operation` |
| F5 | `tests/trigger_foreground.rs::uncertain_execution_stays_attributed_to_the_original_activation_without_retry` |
| F6 | `tests/trigger_foreground.rs::active_capacity_defers_but_does_not_disqualify_another_execution_for_the_same_issue` |
| P1 | `tests/support/trigger_provider_reads.rs::all_six_read_only_discovery_paths_use_real_provider_construction_without_fake_visits` |
| P2 | `tests/support/trigger_provider_reads.rs::discovery_rejects_missing_credentials_scope_changes_and_redacts_provider_echoes` |
| P3 | `tests/support/trigger_provider_reads.rs::unknown_native_discovery_scope_requires_proof_before_settlement` |
| F7 | `tests/trigger_foreground.rs::discovery_uncertainty_prevents_clean_shutdown_even_without_active_workflows` |
| F8 | `tests/support/trigger_foreground_review.rs::shutdown_deadline_covers_an_execution_already_stopping_through_its_handle` |
| F9 | `tests/support/trigger_foreground_review.rs::foreground_stop_preserves_committed_observations_without_accepting_late_results` |

## Factory configuration scenarios

| Scenario | Checks |
| --- | --- |
| Load without a file registry | D1 |
| Unsupported version | D2 |
| Missing starting point | D3 |
| Explicit manual starting point | D4 |
| Trigger names are local | D1 |
| Shared connections and multiple sources | D1 |
| Grouped criteria | D1, S1 |
| Malformed criterion | D3 |
| Inherited backlog behavior | D5 |
| Invalid setting | D5 |
| Source edit after activation | F1, C10 |
| Existing snapshots remain intact | D4, D6, L1 |
| New source uses old format | D2 |

## Workflow trigger scenarios

| Scenario | Checks |
| --- | --- |
| Manual invocation is explicitly available | C1, F2 |
| No implicit manual starting trigger | D1 |
| Shared tracker with different workflows | D1 |
| Multiple tracker sources | F2 |
| One trigger with alternative labels | S1, F2 |
| Unsupported condition | S3 |
| Existing match at first startup | O1, F2 |
| Match appeared while ADM was stopped | O1, F2 |
| Existing issue becomes eligible after startup | O2, F2 |
| Workflow overrides project backlog policy | D5 |
| Previously executed issue still meets the criteria | C1, F2 |
| Unchanged issue across polls | O2, F2 |
| Re-entry under default behavior | O3, F2 |
| Workflow disables re-entry activation | O3 |
| Real integration composition | P1, F2 |
| Offline validation | CLI1 |
| Incomplete startup discovery | S3, F3 |
| Conditions change between polls | O2 |
| One tracker fails | S4, S5 |
| Similar identifiers from different trackers | I1 |
| Author chooses cross-tracker interactions | I1 |
| Interrupted execution startup | C2, C3, C7, C10 |
| Another activation while earlier work is running | C1, F6 |
| Storage cannot commit | C2 |
| Author defines subsequent work separately | F4 |
| Stop during an in-flight poll | S6, P3, F7, F8, F9, C11 |
| Offline inspection | C6, C9, F1, F3, F5 |

## Evidence boundaries

- `src/triggers/catalog/tests.rs` adds deterministic pre-commit barriers for both
  issue observations and manual invocations. Stopping after the transaction is
  prepared rolls back observations, activations and identity allocation; a separate
  concurrency check orders an already-committing receipt before the stop fence.
- C9 checks recovery blocks without tracker access, initialization, repair or writer
  leases. F1/F5 also inspect preserved holds and reconciliation-required evidence.
- C10 retries a lost manual acceptance acknowledgement after changed/removed
  declarations, preserving the original frozen input while rejecting new starts.
- F8 bounds an already-stopping controller's join and retains unconfirmed-quiescence
  evidence rather than treating the closed request channel as a completed shutdown.
- P1/P2 use all six real provider request builders behind isolated transports.
  No installed tool, provider account, permissions tier or production mutation is tested.
- C2/C3/C7 cover acceptance and publication interruptions separately from runner
  recovery. F1/F5 retain frozen input, completed work, human waits, holds and uncertainty.
- O4/O5/C5/F6 distinguish resource pressure from work eligibility; no issue claim,
  first/subsequent-work classifier, history-based exclusion or rerun operation is inserted.
- P3/F7 prevent clean-stop claims for unsettled discovery scopes, even without an
  active workflow. Native broker evidence must outlive failed controller clients;
  a new reader is not proof that a prior process stopped.
- Run publication currently uses Linux atomic no-replace rename. Unsupported hosts
  refuse that boundary; this is not a claim of portable deployment certification.
