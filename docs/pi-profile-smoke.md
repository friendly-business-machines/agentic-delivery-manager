# Opt-in Pi deployment smoke

## Recorded disposition

**Real subscription completion observed; cancellation inconclusive — deployment uncertified.**

| Evidence | Current record |
| --- | --- |
| Tested profile | `pi-rpc-1.6.1-codex-oauth-low-v1`, Pi package/source 1.6.1 |
| Deterministic coverage | [65-scenario map](adapter-scenario-coverage.md), credential-free Rust fixtures |
| Executable/image binding | `/usr/local/bin/pi`; CLI SHA-256 `e79626f2dd6f94aa45d30f3fa63cd84319a6eefcd150b353cfaf274366926774`; pinned image below |
| Scope | Disposable Linux Docker PID namespace; capability-dropped unprivileged UID, no repository/socket/bind mounts, no pulls or privileged mode |
| Authentication | Existing `openai-codex` subscription; explicit read-only source, access-only lease, no refresh grant copied, no API-key fallback |
| Model/policy | Actual `openai-codex/gpt-6-luna`; verified `low` thinking and 512-token output policy before each prompt |
| Approved budget | At most three short calls; **three original prompt admissions used**, no further calls authorized |
| Normal completion | Two valid attributed `done` envelopes and once-only committed receipts; second run also had verified history checkpoint and clean runner/service/driver teardown |
| Cancellation | Third run attempted pause; local processes stopped, but provider-side cancellation remained unknown; no fabricated pause/completion or replay |
| Cleanup | Generated auth scrubbed; owned containers/volumes removed; temporary access exports removed; original login never opened for write by this integration |
| Certification decision | **Uncertified**: operation-wide remote cancellation and live reuse/continuation/replacement not established |

Pinned image: `sha256:fbebf2809fcdd29d80b978f65095dfc1d72220170f70feedab3d39d5fdfe50df`.
No installation or image pull was performed. Subscription quota, not an API-key
billing account, was used. Initial environment/bootstrap attempts admitted **zero**
prompts; they do not hide extra model retries. Three separately identified fresh
runs then used the approved three-prompt allowance:

- `/tmp/adm-smoke-evidence-IcNGDBbZ`: first completion, receipt acknowledged at
  revision 4. Revealed Pi's generated empty catalog file and a stale native-owner
  receipt cache causing conservative cleanup uncertainty; fixes have regressions.
- `/tmp/adm-smoke-evidence-BTPpANKI`: second completion, receipt acknowledged at
  revision 4, original input retained, history checkpoint sealed; all cleanup layers
  clean. `cleanup.json` records removal of the owned container and volume.
- `/tmp/adm-smoke-evidence-jBPqp7YO`: cancellation attempt. Original accepted input
  observed, no completion, explicit remote-cancellation uncertainty; local processes
  and container/volume cleaned. Uncertainty was retained, not relabeled passing.

These local paths contain sensitive private evidence, not portable recovery stores:
copied session files do not retain original filesystem witnesses and cannot authorize
reattachment. Native inventory was verified empty; selected-skill live loading and
session reuse/continuation remain deterministic-only coverage. The original task
8.6 unperformed disposition is historical; section 9 records this actual partial
experiment. The other nine harness families remain pending.

## Preconditions for a later authorized experiment

Obtain explicit operator approval naming the deployment, provider/model, credential
reference, network access, maximum spend/call count and bounded experiment duration.
Supply a conformant `ExecutionScope` appropriate for the **actual** configured tools,
descendants, queued/autonomous work and remote operations. The pidfd no-fork/no-tools
fixture scope is not that provider. Missing scope or opt-in blocks this procedure.
Do not install, update, sign in, select fallback models, or broaden authority.

Use a disposable nonproduction working directory and private run-state root with
no Beads, Git/worktree operations or production delivery. Independently approve and
capture the actual executable digest, Pi version, cwd identity, protocol profile,
explicit environment, authority and model/credential references. Version probing,
if needed, is an explicitly scoped bounded preparation action, not hidden in
identity capture. Keep credential values out of argv, frozen factories, reports,
normal diagnostics and shared logs; retained native output/session files remain
sensitive and are not universally sanitized.

There is no `adm run` frontend. The explicit opt-in example is compiled with
`cargo build --offline --example pi_subscription_smoke` and launched by
`bash examples/run_subscription_smoke.sh --authorize-openai-subscription-smoke`
(optionally `--cancel`). **Do not run another experiment without renewed call
approval: this session's three-call allowance is exhausted.** Without the flag,
the launcher/example are inert. Each invocation admits at most one original input.
The launcher stages a compiled Rust host and access-only lease into the pinned
existing image, using a private disposable evidence volume, never a repository,
source-code, host-login or Docker-socket mount. The Rust host and Pi both run inside
the namespace; the Docker socket stays outside. The container filesystem is disposable
and writable, with all capabilities dropped and no-new-privileges. This embedding composes `ConfiguredPreparation`,
`PiDriver`, the explicit registry, `prepare_live`, `ServicePort`, and the existing
runner/context/clock boundaries. It must collect the evidence below without adding
a second scheduler or pretending fixture-only RPC commands exist in real Pi.

## Bounded checks and evidence

1. **Preparation without workflow input.** Check the actual executable/profile,
   isolated flags/settings/environment, exact session/model state and required
   retry/queue/abort controls. Verify no extensions, MCP, templates, context files
   or implicit trust load. Stop if the source/version contract or controls differ.
2. **Empty and selected skills.** In separately authorized minimal runs, check an
   empty native inventory and one harmless explicitly captured skill. Record exact
   native names/owned paths and `cli`/`temporary`/`top-level` provenance, plus resource
   digests. Source edits must not change captured resources. Do not execute scripts
   or derive tool grants from skill metadata.
3. **Strict completion.** Use a finite minimal frozen agent visit with an explicit
   proposal/task context and one declared outcome. Record immutable run/operation/
   visit/session/lineage identities, original input reference/frame digest, actual
   model, authoritative final envelope and native settlement. Require independent
   matching whole-scope quiescence and a committed runner receipt before success.
   Native acceptance, exit, prose or `agent_end` alone is insufficient.
4. **Session policy.** Within the approved call budget, check fresh isolation and
   sequential same-task/agent/lineage reuse only after prior settlement. Parallel
   task/lineage sessions must differ. Verify owned history/witness/checkpoint
   continuity; never infer activity or completion from a file alone.
5. **Real cancellation.** Request pause while an attributable visit is actually
   active, close admission and record queue clearing/retry abort/active abort plus
   idle/settlement and independent managed-scope evidence. Keep observing until the
   runner durably acknowledges pause or reports uncertainty. Parent exit/client
   cancellation/store release are not sufficient. If completion wins the full
   terminal-pair race first, record that fact: it does not test active cancellation.
   Another attempt needs remaining explicit call/spend authorization, never an
   automatic business retry. A test that never reaches active cancellation is
   **inconclusive**, not certified.
6. **Paused replacement and controlled continuation.** Replace/rebind the controller
   while paused; verify original identities, effective hold, counts and allowance
   remain unchanged with no implicit activation. Only explicitly resume if native
   and scope proofs permit original-session continuation and the original accepted/
   observed input survives in sealed history. Record a separate continuation
   admission/new child generation, never another initial prompt. Lost acceptance
   remains uncertain; do not repeat it to obtain a passing report.
7. **Always clean up.** Attempt runner shutdown/join, `ServiceOwner::close`, native
   driver closes and store-release observation even if an earlier step fails.
   Report every unresolved operation/scope; release journal owners last. Verify no
   owned native work or implicit detached service remains. Do not delete uncertain
   evidence to make teardown appear clean.

## Report for that exact deployment

Retain nonsecret executable/version/digest, host/profile and scope implementation/
version/capabilities; approved model/tool/reference identities (not values); exact
inventory/resource evidence; logical/native session and input/continuation bindings;
validated outcome and committed receipt; cancellation/whole-scope observations;
controller-replacement findings; resource/teardown results and unresolved identities.
Store sensitive raw evidence privately with explicit access/retention policy.

Choose **passed for this exact deployment profile**, **failed**, **inconclusive**, or
**not performed**. Missing required evidence cannot be relabeled passed. State the
call/spend authorization and observations without credentials or raw secret-bearing
prompts. Certification does not extend to other versions, tools, hosts, providers,
profiles or harness families. Update the recorded disposition only after a separately
authorized experiment and review; deterministic tests alone cannot certify it.
