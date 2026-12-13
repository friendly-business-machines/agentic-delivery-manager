# Spec Delta

## MODIFIED Requirements

### Requirement: Bounded adapter-driven execution
The runner SHALL use injected execution, context, and time boundaries with a positive bound on in-flight operations. Live work SHALL require explicitly selected, preflighted adapters; fake execution adapters and simulated human inputs SHALL remain side-effect-free. Validation SHALL remain separate and side-effect-free. Adapter selection SHALL NOT implicitly enable Beads integration, Git mutations, production proposal delivery, or background delivery services.

#### Scenario: Execution capacity is bounded
- **WHEN** a fork has more ready operations than the configured capacity
- **THEN** dispatch respects that capacity without dropping ready branches or blocking completion processing

#### Scenario: Fakes cannot launch delivery side effects
- **WHEN** a fake-driven workflow declares commands and agents with selected skill scripts
- **THEN** only fake operations are recorded and no command, script, harness, Beads, Git mutation, or network action is invoked

#### Scenario: Explicit live execution remains bounded
- **WHEN** a caller explicitly provides conformant Pi and command adapters to execute a frozen workflow
- **THEN** the same runner applies its capacity, persist-before-dispatch, stop, limit and receipt rules without delegating workflow scheduling to a harness

#### Scenario: Validation with live adapters installed
- **WHEN** factory validation runs on a host with live harness executables, credentials and adapter configuration
- **THEN** it neither probes those executables nor constructs adapters, opens execution journals, prompts agents, executes commands, or requests human input
