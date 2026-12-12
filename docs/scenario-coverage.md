# First-slice scenario coverage

Each row maps an OpenSpec scenario to concrete integration tests (`tests/<module>.rs::function`). `tests/coverage.rs` checks that every scenario has a row and every referenced test exists. It reads this change's active delta specs or its unique dated archive after archiving, not later revisions of the main specs. A temporary-fixture test exercises both layouts without archiving the real change. Run all tests with `cargo test --all-targets`.

These tests prove definition loading, graph validity, captured data, and pure decisions—not delivery execution. Deferred behavior is recorded in the change design and must receive its own runtime tests in later changes.

| Capability | Scenario | Tests |
| --- | --- | --- |
| factory | Load without a file registry | source_capture::discovers_without_registry_and_keeps_helpers_separate |
| factory | Unsupported version | source_capture::strict_documents_and_identifiers |
| factory | Add a workflow file | source_capture::discovers_without_registry_and_keeps_helpers_separate |
| factory | Reusable agent reference | factory_loading::multiple_workflows_share_declared_agents |
| factory | Duplicate definitions | source_capture::duplicate_agents_and_api_shadowing_fail, factory_loading::no_partial_factory_or_duplicate_workflow_is_accepted |
| factory | Import a local helper | evaluation::supplied_helpers_and_ordinary_functions_work |
| factory | Filesystem enumeration order changes | factory_loading::filesystem_creation_order_does_not_change_the_snapshot, factory_loading::distinct_unix_workflow_paths_keep_independent_sources_and_graphs |
| factory | External instruction symlink | source_capture::symlink_escapes_cycles_and_skill_boundaries_fail_before_reading |
| factory | Manifest outside the project | source_capture::symlink_escapes_cycles_and_skill_boundaries_fail_before_reading |
| factory | Repeated node declaration | graphs::graph_integrity_and_node_contract_errors |
| factory | Misspelled agent setting | source_capture::strict_documents_and_identifiers |
| factory | Markdown instructions without Pi installed | source_capture::directory_overrides_and_prompt_relative_resolution |
| factory | Conflicting instruction sources | source_capture::strict_documents_and_identifiers |
| factory | Add a skill bundle | source_capture::discovering_a_skill_does_not_grant_agent_availability |
| factory | Conflicting skill identities | source_capture::duplicate_and_malformed_skill_metadata |
| factory | Reviewer-only skill | source_capture::availability_is_explicit_and_resources_are_captured_not_run |
| factory | Unknown skill reference | source_capture::skill_reference_errors_and_budgets |
| factory | Skill changes after loading | factory_loading::snapshot_owns_prompt_and_skill_bytes_and_ignores_later_edits |
| factory | Skill resource escapes its bundle | source_capture::symlink_escapes_cycles_and_skill_boundaries_fail_before_reading, source_capture::skill_metadata_containment_precedes_parsing_for_every_bundle, source_capture::cached_skill_metadata_still_obeys_the_bundle_boundary |
| factory | Function builds workflow data | example_factory::checked_example_has_the_prescribed_task_loop_parallelism_and_availability |
| factory | No workflow result | evaluation::nondata_cyclic_and_malformed_results_are_rejected |
| factory | Attempted delivery during loading | evaluation::capabilities_and_dynamic_code_fail_closed |
| factory | Discovered helper import | evaluation::supplied_helpers_and_ordinary_functions_work |
| factory | Unbounded definition loop | evaluation::time_recursion_source_and_result_limits_are_real |
| factory | Invalid or oversized declaration result | evaluation::nondata_cyclic_and_malformed_results_are_rejected, evaluation::time_recursion_source_and_result_limits_are_real |
| factory | No evaluation process launch | cli::validation_never_runs_commands_skill_scripts_or_external_adapters |
| factory | Source changes after loading | factory_loading::snapshot_owns_prompt_and_skill_bytes_and_ignores_later_edits |
| factory | Repeated unchanged load | factory_loading::identical_factories_have_stable_fingerprints_without_absolute_roots |
| factory | Discovery after a snapshot | factory_loading::snapshot_owns_prompt_and_skill_bytes_and_ignores_later_edits |
| factory | Command declaration with side effects | cli::validation_never_runs_commands_skill_scripts_or_external_adapters |
| factory | Skill contains executable resources | cli::validation_never_runs_commands_skill_scripts_or_external_adapters |
| factory | Project selected from elsewhere | cli::current_and_explicit_project_success_without_ancestor_search |
| factory | Invalid Python or graph reference | cli::errors_have_sources_and_never_print_success |
| workflow | Runtime task-delivery loop | example_factory::checked_example_has_the_prescribed_task_loop_parallelism_and_availability |
| workflow | Rework without a mandatory cap | graphs::loops_caps_defaults_and_terminal_only_graphs |
| workflow | Dangling route | graphs::graph_integrity_and_node_contract_errors |
| workflow | Review requests changes | decisions::route_counts_are_not_node_visits_and_scopes_do_not_leak |
| workflow | Unknown completion | decisions::supplied_outcomes_pending_input_and_terminals |
| workflow | Fresh default | graphs::loops_caps_defaults_and_terminal_only_graphs |
| workflow | Explicit task-session reuse | graphs::loops_caps_defaults_and_terminal_only_graphs |
| workflow | Optional verification after any exit | graphs::commands_can_route_every_exit_to_explicit_verification |
| workflow | Supplied process result | decisions::process_outcomes_are_only_mechanical_facts |
| workflow | Command retry policy | graphs::strict_wire_types_reject_extra_fields_invalid_kinds_and_limits |
| workflow | Debugging choices | graphs::human_choices_are_not_fixed_approval_vocabulary |
| workflow | No decision yet | decisions::supplied_outcomes_pending_input_and_terminals |
| workflow | Concurrent tests and review | example_factory::checked_example_has_the_prescribed_task_loop_parallelism_and_availability |
| workflow | Ambiguous join | graphs::parallel_structure_rejects_escapes_crossings_and_bad_pairs |
| workflow | Branch escapes during rework | graphs::parallel_structure_rejects_escapes_crossings_and_bad_pairs, graphs::workflow_entry_cannot_bypass_a_parallel_fork, graphs::runtime_handler_cannot_bypass_a_parallel_fork, graphs::nested_fork_entry_requires_its_outer_fork |
| workflow | Rework after joining | graphs::loops_caps_defaults_and_terminal_only_graphs |
| workflow | One branch waits for input | decisions::joins_require_all_current_round_receipts_without_erasing_old_facts |
| workflow | Old results after rework | decisions::joins_require_all_current_round_receipts_without_erasing_old_facts |
| workflow | Three rework traversals | decisions::route_counts_are_not_node_visits_and_scopes_do_not_leak |
| workflow | Separate task budgets | decisions::route_counts_are_not_node_visits_and_scopes_do_not_leak |
| workflow | Invalid configured limit | graphs::limits_are_optional_scoped_positive_and_have_valid_handlers |
| workflow | Default waiting policy | example_factory::checked_example_has_the_prescribed_task_loop_parallelism_and_availability |
| workflow | Explicit elapsed-time policy | graphs::limits_are_optional_scoped_positive_and_have_valid_handlers |
| workflow | Rework allowance exhausted | decisions::route_counts_are_not_node_visits_and_scopes_do_not_leak |
| workflow | Declared handler | decisions::proposal_caps_share_allowance_and_handlers_do_not_reset_it |
| workflow | Factory-defined delivery endpoint | graphs::loops_caps_defaults_and_terminal_only_graphs |
| workflow | No hidden recovery workflow | graphs::loops_caps_defaults_and_terminal_only_graphs |

## Additional verification regressions

- `source_capture::distinct_unix_skill_resource_paths_are_preserved` covers literal backslashes versus nested resource paths.
- `source_capture::unsupported_source_path_encodings_fail_explicitly` covers non-UTF-8 workflow, helper, agent, and selected resource paths whose lossy representations collide.
- `coverage::scenario_coverage_survives_archiving` preserves the original scenario set after moving a temporary change into its dated archive, ignoring unrelated archives and later main specs.
- `coverage::ambiguous_scenario_archives_are_not_silently_selected` requires an unambiguous archive rather than depending on enumeration order.
