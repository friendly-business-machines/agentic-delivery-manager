# Scoped native-tool transport

`issues::process::NativeProcessPort` is the bounded native-tool boundary for the
Backlog.md/Beads adapters, not a workflow command wrapper or a command/harness
execution adapter. No tracker is installed, initialized, logged into, synchronized,
or started by constructing this port. Provider implementations remain separate.

## Required embedding scope

Construction takes a frozen local `TrackerConnection`, a selected project `Dir`
capability, an explicit `NativeEnvironment`, optional `ProcessScope`, and positive
`ProcessLimits`. **No scope means no launch.** A scope reporting `Unavailable` is
also refused before cwd preparation or tool invocation. There is no plain-process,
PID-only, shell, or production-registry fallback.

The embedding supplies the process-scope service; this change does **not** supply
an OS containment manager. A suitable service must:

- advertise tracked-descendant containment and own jobs independently of observer
  futures (for example, using an already provisioned host containment service);
- launch the exact program/argv with cleared inherited environment, closed stdin,
  and cwd established from the supplied directory capability rather than a racy
  path string;
- correlate run/visit/operation/subcall identities, refuse duplicate launch IDs,
  and serialize cancellation intent against late/unacknowledged launch;
- implement nonblocking cancellation requests and bounded asynchronous inspection;
- report `Stopped` only after **all** tracked descendants have stopped, never merely
  after reaping a direct child or losing its PID/handle.

This is an explicit embedding trust contract, not independent verification that a
scope implementation is honest, a portable process sandbox, or distributed fencing.
The included `FakeProcessScope` is only an in-memory test broker. It never launches
an installed program or falls back to live execution.

## Inputs and outputs

The configured executable is passed unchanged as one program path; it is not split
into a command string. Relative tracker roots are opened from the selected project
capability without symlink traversal, with no ancestor-project discovery or missing
store initialization. Provider preflight must still verify the actual existing
store, supported tool version, topology, hooks, and no-auto-administration settings.

`NativeArgs` separates protocol words, long flags, `--flag=value` user data, and
non-option positional identifiers. NULs/invalid flags/option-like positional IDs
are refused. Markdown/newlines/metacharacters in option values stay one argv element;
no shell expansion occurs. A terminal end-of-options value stays last; later
protocol flags are inserted before its marker, never appended to comment/title text.
The pinned Beads codec adds only fixed JSON-envelope/cwd-local-store selectors and
machine-global shared-server suppression, not arbitrary user-controlled variables.
Provider codecs must additionally validate their native
ID/flag grammar and use only their pinned operation protocols.

`NativeEnvironment` accepts only explicit PATH/HOME/XDG/temp/locale/timezone values,
not arbitrary tracker/authentication/control variables or a host environment dump.
The launch fixes `LC_ALL=C.UTF-8`, `NO_COLOR=1`, and `TERM=dumb`. No tracker credential
is transferred to a harness. Local tools can still read user configuration or run
hooks internally: process tracking does not grant an OS permission sandbox, and the
adapters must reject unsafe administrative settings before invoking mutating tools.

Defaults:

| Bound | Default |
| --- | --- |
| Queue/cwd/launch/drain/exit/inspection deadline | 30 seconds |
| Cancellation inspection grace | 5 seconds |
| stdout | 8 MiB |
| stderr | 64 KiB |
| program + argv | 1 MiB / 256 arguments |
| Concurrent or unresolved scope slots | 4 |

Host limits must be positive and representable. Stdout, stderr, and exit are polled
concurrently. Bytes are checked before appending; empty/ready streams cannot spin
forever. Raw `NativeOutput` is transient and has no Debug/Serialize dump. Adapters
must parse and sanitize typed evidence; nonzero exit alone does not prove a mutation
was not applied. Strict version checks retain no actual tool output in diagnostics.

Timeout, output overflow, stream failure, lost launch acknowledgement, or dropped
observers request scope cancellation. The error remains `MayHaveStarted` even if
local stopping subsequently succeeds: stopping a tool does not undo native writes
or prove that an existing server finished remote processing. Unknown scopes retain
their capacity permit until `cancel` obtains a stopped-scope attestation. Dropping
the port requests cancellation for remaining jobs; embedders must retain their scope
service/recovery evidence rather than treating port destruction as quiescence.

`tests/issue_process.rs` verifies these contracts with fake scopes only, including
missing containment, argv/environment/cwd, executable/version errors, stream bounds,
late launch cancellation, retained unknown capacity, and live-descendant uncertainty.
No installed CLI, real process-scope backend, or live Backlog.md/Beads topology has
been verified by those tests.
