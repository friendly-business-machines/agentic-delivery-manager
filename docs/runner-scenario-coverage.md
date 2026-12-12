# Runner scenario coverage

This checklist maps all **55 delta scenarios** to executable tests, separately from
the archived factory-definition coverage in `scenario-coverage.md`. These are library
and fake-service tests, not evidence of production Pi/command/Beads delivery.

## Foundation evidence

| Component | Tested behavior | Tests |
| --- | --- | --- |
| dependencies | Real bundled SQLite transactions, rollback, second connection, blocking worker | runner_compatibility::bundled_sqlite_transactions_run_off_the_async_scheduler |
| worker resources | Multiple lifetime-long store workers do not starve a one-thread Tokio blocking pool or read-only inspection | run_store::long_lived_store_workers_do_not_starve_the_tokio_blocking_pool |
| records | Typed identities, serialization, invalid frontier/reference rejection | runner_records::identities_and_frontier_roundtrip_and_reject_inconsistent_records |
| counters | Portable round trip, duplicate/invalid rows, preserved allowance | runner_records::portable_counters_preserve_allowances_and_reject_duplicate_or_invalid_rows |
| branch records | Round/question round trips and rejected fork/join bypasses | runner_records::round_and_question_records_preserve_ownership_and_reject_branch_bypasses |
| fake execution | Never-started proof, running/suspended/completed states, original identity on reattachment, lost evidence is unknown | runner_ports::fake_evidence_survives_controllers_and_never_guesses_from_lost_evidence |
| fake controls | Explicit branch-local context and monotonic controlled time | runner_ports::contexts_are_branch_local_and_clock_is_explicitly_controlled |
| fake interruption | Delayed cancellation and disconnected completion evidence | runner_ports::disconnected_completion_remains_inspectable_and_cancellation_can_be_delayed |
| fake attribution | Reattachment preserves payload, lineage/context, and observer epoch ordering | runner_ports::fake_reattachment_rejects_changed_payload_lineage_context_and_old_epochs |
| duration encoding | Subsecond duration round trip and overflow rejection | runner_records::runtime_durations_preserve_subseconds_and_reject_overflow |
| host bounds | Unrepresentable channel/timer limits reject before dispatch without panicking | runner_execution::unrepresentable_resource_settings_fail_before_dispatch_instead_of_panicking |
| integrated trace | Two task iterations, reusable sessions, parallel command/agent work, human waiting, task/proposal caps, spent-budget handler; six restart boundaries | runner_execution::integrated_task_parallel_human_limit_and_runtime_traces_match_at_six_restart_boundaries |
| stalled inspection stop | Preempt recovery inspection, retain chargeable cancellation delay and proof barrier, allow subsequent stop inspection to finish | runner_execution::pause_preempts_stalled_reconciliation_inspection_but_waits_for_quiescence |
| paused inspection shutdown | Recheck a cached suspended visit and release local ownership without implicit resume | runner_execution::shutdown_preempts_inspection_rechecking_an_already_paused_visit |
| expiry inspection stop | Preempt inspection during expiry and withhold the handler until quiescence | runner_execution::runtime_expiry_preempts_stalled_inspection_and_keeps_the_handler_behind_quiescence |
| failed-store inspection stop | Attempt best-effort suspension even when a recovery or stop inspector is stalled | runner_execution::storage_failure_preempts_both_recovery_and_stop_inspectors_for_best_effort_suspension |
| durable automatic pause | Repeated crashes during reconciliation retain exhausted counters, round/visit/session identities, and no reattachment | runner_execution::automatic_cap_pause_survives_repeated_crashes_during_reconciliation_without_reattachment |
| capped stop reconciliation | Reconciliation during an unhandled cap stop cannot resume its running sibling | runner_execution::reconciliation_during_a_cap_stop_cannot_reattach_the_running_sibling |

## Implemented local-state scenarios

These rows isolate store behavior; coordinator and recovery evidence appears below.

| Capability | Scenario | Tests |
| --- | --- | --- |
| state | Definitions change after creation | run_store::inspection_and_reopen_keep_captured_sources_after_original_definitions_disappear |
| state | No source tree is needed for recovery | run_store::inspection_and_reopen_keep_captured_sources_after_original_definitions_disappear |
| state | Crash before dispatch intent commits | run_store::transitions_are_atomic_and_lost_acknowledgements_do_not_reset_state |
| state | Crash while a completion commits | run_store::receipt_cursor_and_counter_commit_together_and_cannot_be_rewritten |
| state | Concurrent writer is refused | run_store::local_writer_is_exclusive_while_readers_observe_committed_revisions |
| state | Reader observes a committed revision | run_store::local_writer_is_exclusive_while_readers_observe_committed_revisions |
| state | Dead writer is replaced locally | run_store::killed_controller_releases_os_lock_and_new_epoch_rejects_stale_state |
| state | Unsupported state version | run_store::unsupported_versions_corrupt_snapshots_duplicate_keys_and_bad_frontiers_fail_closed |
| state | Snapshot or progress is inconsistent | run_store::unsupported_versions_corrupt_snapshots_duplicate_keys_and_bad_frontiers_fail_closed, runner_records::round_and_question_records_preserve_ownership_and_reject_branch_bypasses, runner_execution::archived_ledger_references_columns_and_identity_high_water_fail_closed |
| state | Environment identity differs | run_store::local_writer_is_exclusive_while_readers_observe_committed_revisions |
| state | Inspect a stopped run | run_store::private_store_roundtrips_frozen_factory_and_validates_before_creation |

## Implemented graph-execution scenarios

| Capability | Scenario | Tests |
| --- | --- | --- |
| execution | Execute without source evaluation | runner_execution::frozen_agent_execution_does_not_reevaluate_captured_python |
| execution | Invalid execution request | run_store::private_store_roundtrips_frozen_factory_and_validates_before_creation |
| execution | Rework creates a new visit | runner_execution::visits_are_new_but_duplicate_receipts_do_not_repeat_routes_or_counters |
| execution | Missing task binding | runner_execution::task_binding_is_explicit_and_sessions_are_isolated_by_task_agent_and_lineage |
| execution | Different branch tasks | runner_execution::task_binding_is_explicit_and_sessions_are_isolated_by_task_agent_and_lineage |
| execution | Command exit is mechanical | runner_execution::mechanical_command_results_take_only_the_declared_routes |
| execution | Invalid completion | runner_execution::visits_are_new_but_duplicate_receipts_do_not_repeat_routes_or_counters |
| execution | Duplicate completion | runner_execution::concurrent_duplicate_receipts_apply_one_allowance_and_transition |
| execution | Independent branches progress concurrently | runner_execution::nested_rounds_join_once_and_old_receipts_cannot_release_a_new_round |
| execution | Nested rounds rejoin | runner_execution::nested_rounds_join_once_and_old_receipts_cannot_release_a_new_round |
| execution | Old round result | runner_execution::nested_rounds_join_once_and_old_receipts_cannot_release_a_new_round |
| execution | A sibling finishes during human waiting | runner_execution::human_waiting_preserves_siblings_and_choices_during_pause_wait_for_resume |
| execution | Choice for an obsolete question | runner_execution::declared_pathway_handler_does_not_increment_or_reset_exhausted_allowance |
| execution | Fresh visit after rework | runner_execution::visits_are_new_but_duplicate_receipts_do_not_repeat_routes_or_counters |
| execution | Task-local reuse isolation | runner_execution::task_binding_is_explicit_and_sessions_are_isolated_by_task_agent_and_lineage, runner_execution::task_session_reuse_never_crosses_agent_identity |
| execution | Fourth traversal after restart | runner_execution::fourth_rework_after_restart_is_denied_without_repeating_the_suspended_visit |
| execution | Task and proposal allowances | runner_execution::task_allowances_are_separate_while_explicit_proposal_allowances_are_shared |
| execution | Exhaustion handler preserves the counter | runner_execution::declared_pathway_handler_does_not_increment_or_reset_exhausted_allowance |
| execution | Execution capacity is bounded | runner_execution::bounded_capacity_remains_responsive_and_round_robin_prevents_branch_starvation |
| execution | Fakes cannot launch delivery side effects | runner_execution::fake_agents_commands_and_selected_skill_scripts_have_no_delivery_side_effects |
| execution | Terminal-only workflow | runner_execution::terminal_only_and_frozen_graph_execution_need_no_python_or_adapter |

## Implemented timing and stop scenarios

| Capability | Scenario | Tests |
| --- | --- | --- |
| execution | Human-only waiting is excluded by default | runner_execution::human_only_time_is_excluded_by_default_and_pause_time_is_always_excluded |
| execution | Human waiting overlaps other work | runner_execution::mixed_parallel_work_counts_once_then_human_only_waiting_stops_the_clock |
| execution | Human waiting is explicitly included | runner_execution::human_only_time_is_excluded_by_default_and_pause_time_is_always_excluded |
| execution | Administrative pause and downtime | runner_execution::checkpointed_nine_of_ten_seconds_resumes_with_one_second_not_a_new_budget, runner_execution::administrative_pause_waits_for_quiescence_and_charges_cancellation_delay |
| execution | Runtime expiry has no handler | runner_execution::periodic_checkpoint_observes_expiry_without_a_completion_or_control_tick |
| execution | Exceptional handler waits for cancellation | runner_execution::runtime_handler_waits_for_quiescence_ignores_old_rounds_and_survives_restart_once |
| execution | Late result after runtime expiry | runner_execution::runtime_handler_waits_for_quiescence_ignores_old_rounds_and_survives_restart_once |
| execution | Expiry during an administrative stop | runner_execution::runtime_expiry_during_administrative_stop_stays_held_across_restart_until_resume |
| execution | Pause acknowledgement is delayed | runner_execution::cancellation_grace_never_fabricates_a_successful_pause, runner_execution::shutdown_acknowledges_only_durable_quiescence_and_released_local_ownership |
| execution | Resume a partially completed fork | runner_execution::partial_fork_restart_preserves_round_receipts_task_binding_and_parent_context |
| state | Downtime does not consume the remaining allowance | runner_execution::checkpointed_nine_of_ten_seconds_resumes_with_one_second_not_a_new_budget |
| state | Exhaustion handler survives restart | runner_execution::runtime_handler_waits_for_quiescence_ignores_old_rounds_and_survives_restart_once |
| state | Unclean stop leaves a checkpoint gap | runner_execution::unclean_stop_discloses_unmeasured_time_instead_of_guessing_from_downtime |

## Implemented same-environment recovery scenarios

| Capability | Scenario | Tests |
| --- | --- | --- |
| execution | Completed run stays complete | runner_execution::a_completed_run_reopens_without_new_visits_operations_or_budget_changes |
| state | Committed receipt is delivered again | runner_execution::receipt_commit_failures_never_acknowledge_or_release_successors_before_recovery |
| state | Restart at a pending question | runner_execution::nested_partial_joins_and_unanswered_or_held_answers_survive_restart |
| state | Restart with a partial join | runner_execution::nested_partial_joins_and_unanswered_or_held_answers_survive_restart, runner_execution::partial_fork_restart_preserves_round_receipts_task_binding_and_parent_context |
| state | Operation finished before its receipt persisted | runner_execution::finished_command_without_a_persisted_receipt_is_reconciled_not_retried |
| state | Operation is still resumable | runner_execution::running_operation_reattaches_original_visit_and_session_under_a_new_epoch |
| state | Intent was never dispatched | runner_execution::authoritative_never_started_evidence_dispatches_the_original_intent_identity |
| state | Operation state cannot be established | runner_execution::lost_service_evidence_and_contradictory_never_started_proof_cannot_retry_a_command, runner_execution::restart_reconciles_every_unfinished_branch_before_releasing_known_successors |
| state | Completion persistence fails | runner_execution::receipt_commit_failures_never_acknowledge_or_release_successors_before_recovery |
| state | Pause persistence fails | runner_execution::failed_quiescent_checkpoint_never_reports_a_durable_pause_and_reopen_uses_sqlite_truth |

`runner_documentation::every_runner_delta_scenario_has_exactly_one_checklist_row_with_executable_tests`
enforces exact scenario coverage and executable test references. The archive fixture
moves both original deltas to an arbitrary dated archive and ignores unrelated archives
and future main specs; missing/ambiguous originals fail instead of silently falling back.

The integrated fixture compares the uninterrupted logical trace with replacements at
intent, adapter-start, committed-receipt, completed-join, administrative-pause, and
runtime-handler boundaries. It compares visit/operation/question/session identities,
contexts, branch ancestry, receipts, counters, session bindings, consumed duration,
spent-handler state, terminal result, and unique fake starts. Writer epoch/revision are
expected to change; crash-tail uncertainty is asserted separately, never erased from
the real stored state. No production side effects or portable restoration are claimed.
