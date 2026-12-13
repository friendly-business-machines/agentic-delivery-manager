# Pi 1.6.1 protocol fixture provenance

Candidate package baseline: `@earendil-works/pi-coding-agent` **1.6.1**. Inspected
read-only from the installed package during implementation. No Pi executable was
started, authenticated or prompted to produce this fixture. This is a constructed
conformance corpus, not a recording or certification of an actual deployment.

`profile.json` is ADM's source-matched supported-feature declaration, **not** a
native Pi capability-advertisement message. Pi 1.6.1 has no universal capability
RPC: the profile/version declaration establishes the documented `agent_settled`
contract, while setup probes the actual resource, state and cancellation controls.
Unknown versions or profiles missing those declared contracts fail before prompts.
Runtime event conformance is tested separately; a lying/replaced binary is not
certified merely because it prints a version string. Executable identity must match
the approval and actual deployment smoke remains separately opt-in.

`get-state.json` follows the installed RPC `get_state` response fields with a
constructed model/session. The std-only executable fixture replays this shape and
can remove controls/resources/identity fields. Its profile modes panic if any
workflow prompt is submitted during setup. These fixtures exercise control setup,
not paid model interaction. The same executable's `turn-*` modes construct the
source-matched user/assistant `message_end`, `agent_end` and `agent_settled` shapes,
including the response disposition. They can hold acceptance until a correlated
test-only release command, return queued/handled/rejected, omit settlement, or lose
acceptance. Cached pre-input messages and text deltas deliberately look plausible
but have no result authority. The final text is deliberately not a workflow outcome:
these tests establish correlation/lifecycle, not scope certification.
`turn-json` also constructs the exact outcome IDs from the frozen context, and
`turn-json-late` releases buffered terminal bytes only after cancellation for
negative routing tests. `control-*` modes retain independent counters, can stall
an inspector or abort acknowledgement, and panic on any unexpected prompt. Child
exit is observed separately from synthetic managed-descendant scope activity.

`driver-auto`/`driver-pause` additionally consume the actual generated session argv,
write constructed owned user/assistant history, and allow exactly one business
input per process. The Linux driver tests use a pidfd-backed **no-fork/no-tools
fixture-only scope**, not PID equality as a production lifecycle proof. They cover
native slot release, task reuse, writer replacement retaining pause, and explicit
new-child continuation in the original visit/session. Old controls retain their old
pipe/fence; lost continuation acceptance survives journal reopen without replay.
No installed Pi, model credentials, network or paid service participates.

`session.jsonl` is a constructed v3 header/model/user/assistant history shape.
The session tests retain their exclusively created owned header and append only
this fixture's entries. Even its successful assistant containing an outcome object
cannot establish completion, quiescence, or permission to replay. ADM writes a
private v3 header before native startup: source-matched `SessionManager.open` loads
a header-only file without creating a replacement ID or waiting for Pi's lazy
first-conversation file creation. `--session-id` discovers exactly this one file in
its owned session directory, and setup requires the exact returned ID/path/cwd.

`get-commands.json` combines the documented response envelope with the installed
RPC implementation's actual skill entry/source metadata. `@SELECTED_SKILL@` is a
test substitution for an absolute, privately materialized `SKILL.md` path.

Primary references:

- [RPC commands](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/rpc-commands.md#get_commands)
- [RPC source](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/modes/rpc/rpc-mode.ts)
- [Resource loader](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/resource-loader.ts)
- [Skills](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md)

Pinned installed-content SHA-256 (mutable web links alone are not version evidence):

| Installed package file | SHA-256 |
| --- | --- |
| `docs/session-format.md` | `4f8fc42179b332bcf71fe4c85cc95d914853ff7486d68742954a45316b512a4a` |
| `dist/core/session-manager.js` | `bd7a15cc87b3e0ee99c9093fcd4b66694eb6fb6a0db9a809fe03d4fa80242e1f` |
| `dist/main.js` | `aca449fb205c7709e9fa05e6f4b5c914716c700bc7e0d719cd6ea086a12ae7a1` |
| `docs/message-types.md` | `4dc1befb84d59716cfa561a52c3208cd7b9805409258ae296ecf507c3128e7c6` |
| `docs/settings.md` | `8bfe7a57e39f1d496c53975c4e7502926dddacd6c112f30eea4e6c115502fdde` |
| `docs/cli.md` | `2966b16897fdd3451b7c5caccd1d342aff9a2c90fc6825550f76fc1641588331` |
| `docs/json.md` | `f103191816fdcf3627dfc98b89acad8a28eee737697130ddaeb2581131213543` |
| `docs/rpc-commands.md` | `a9b930a96292138e3f06dc9d1346294814eb481b83d77ac705e5047ff7abc2b9` |
| `dist/modes/rpc/rpc-mode.js` | `ac22c3fc51f351427a575a703706bc72a191271d736fdd213c55a7e4ca50e20e` |
| `dist/core/resource-loader.js` | `86a7f4c1112f11a198ce2f23b4abfd1fb534a003ce0afa226b2b6de655a32295` |

The 1.6.1 `get_commands` implementation iterates
`session.resourceLoader.getSkills().skills` directly, independently of the TUI
`enableSkillCommands` setting. It also lists extensions and prompt templates, which
are unexpected for the isolated ADM profile. The resource loader retains explicitly
supplied CLI skill paths under `--no-skills`, marks them `cli`/`temporary`/
`top-level`, and loads skills with `includeDefaults: false`. Native name deduplication
keeps the first skill, so a shadowed expected name must still match its owned path;
matching a name alone is not sufficient.

The managed-settings fixture disables `cacheWarming` explicitly: its 1.6.1 default
is `idle`, which can issue independent model calls after a turn. Retry/provider
retry and automatic compaction are also disabled, alongside all ambient resources,
project trust, telemetry and incidental catalog/version activity. These controls
still do not replace whole-scope stop evidence.

The parser rejects unknown/missing/duplicate/shadowed resources, user/project/package
origins, non-skill commands and incompatible shapes. Files are checked against frozen
bytes before and after the native query. This inventory does not prove sandboxing,
operation completion, quiescence or compatibility of other Pi releases. Full native
lifecycle fixtures and separately opt-in deployment smoke certification remain
required by the integration tasks.
