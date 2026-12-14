# Workflow-trigger implementation checks

Automated checks for `add-factory-workflow-triggers` on the Linux implementation
worktree. These are implementation evidence, not independent review, archive,
publication authorization or production deployment certification.

## Passing checks

| Command | Result |
| --- | --- |
| `cargo fmt --check` | Pass |
| `cargo clippy --all-targets -- -D warnings` | Pass |
| `cargo test --all-targets` | Pass; 704 tests, including 9 review regressions and existing runner/adapter/provider suites |
| `cargo run -- factory validate --project examples/trigger-workflow` | Pass; 2 workflows, no agents or credentials required |
| `cargo run --example trigger-runner` | Pass; manual=1, new matches=2, re-entry=2, ignored restart backlog=0, included backlog=4, fake provider calls=28 |
| `openspec validate --all --strict` | Pass; active change and all 7 main capabilities |
| `git diff --check` | Pass |

The [scenario checklist](trigger-scenario-coverage.md) maps all 40 delta scenarios
to executable checks and validates its references across active/archive locations.
Legacy source APIs and version-1/version-2 snapshot bytes/fingerprints remain covered
by the original fixtures. Empty/null cross-version trigger extensions fail closed.

## Integrated evidence

- All six existing providers perform discovery through their real request builders
  behind isolated fake process/HTTP transports, without synthetic workflow visits.
- GitHub/Linear foreground acceptance exercises actual provider construction,
  grouped criteria, manual starts, backlog/default overrides, new matches and re-entry.
  The example asserts no provider mutation traffic.
- Acceptance transaction failures, lost acknowledgements, partial staging, publication
  interruptions and missing/changed ready state preserve activation/run attribution.
- Restart retains frozen input, completed work, pending human questions and
  administrative holds. Uncertain operations are not restarted or declared complete.
- A native discovery read with unresolved descendants cannot produce a clean-stop
  report. Only attributable native stopped evidence clears the reader's retained
  uncertainty; reader creation is not evidence about a previous reader's processes.
- Capacity pressure is distinct from eligibility. No prior-run history filter,
  implicit issue claim/completion policy or special rerun operation is inserted.
  Authored branches and separate workflows handle initial/subsequent work.

## Review findings resolved

- **Stop/acceptance race:** `StopHandle` serializes the stop fence with final catalog
  commits for both observations and manual starts. Four unit tests include deterministic
  barriers after transaction preparation, a full foreground poll-to-commit race, and
  ordering an already-committing receipt before stop returns. Rollback preserves the
  baseline and activation ordinal; no execution state is created for fenced matches.
- **Shutdown deadline:** an exposed runner handle can already be stopping when the
  foreground shuts down. The request, task join and storage closure now share one
  per-run deadline. The 50ms regression test rejects the former two-second join and
  retains the original activation and unconfirmed-quiescence evidence.
- **Manual retry after definition changes:** lost-acknowledgement retries return the
  original accepted activation after trigger rename, conversion to issue-only, or
  workflow removal. New undeclared starts and identity reuse with different input
  remain rejected.
- **Offline recovery blocks:** `Catalog::inspect_runs` reports missing, mismatched,
  unreadable/corrupt and reconciliation-required execution evidence without tracker
  access, writer leases, repair or dispatch. Tests also inspect administrative holds
  and checkpoint uncertainty. Catalog-only inspection explicitly says `NotInspected`.

The executable references are included in the scenario checklist. No catalog or
legacy snapshot migration is needed for these fixes.

## Unverified boundaries

No live tracker accounts, installed native tracker tools, provider permission tiers
or production mutations were tested. Run publication currently uses Linux atomic
no-replace rename; unsupported hosts refuse publication. Native scopes, credentials,
workspace authority and harness permissions remain explicit embedding responsibilities.
These checks do not establish distributed fencing, exactly-once external effects,
provider-side cancellation, a functional CLI or a detached service.
