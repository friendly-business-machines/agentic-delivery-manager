# Bounded issue HTTP transport

Task 5.2 supplies `issues::http`, a **lower-level native-adapter boundary**, not a
new workflow HTTP escape hatch or a provider implementation. Importing it creates
no client. Existing factory validation remains offline. The four hosted-provider
adapters and two local adapters pass shared fake conformance and integrated runner
checks; see [provider support](issue-provider-support.md). The
[scoped native-process boundary](issue-native-process.md) is available separately
and requires an embedding-provided containment service. Neither pinned protocol
sources nor loopback TLS checks establish live provider compatibility.

## Explicit construction and destinations

Construct `HttpScope::from_connection(name, &frozen_connection)` from a validated,
named hosted connection. The scope binds the exact frozen settings, connection
name, HTTPS origin, API base path, and authentication mode. Local tracker settings
cannot create an HTTP scope. `scope.credentials(&resolved_secret)` supplies an
ephemeral, nonserializable credential capability for that scope only. Rotation
changes the value, not the destination. A different named connection is refused
even if its URL/settings otherwise match.

Use `scope.endpoint(&segments, &query_pairs)` to append encoded data segments.
GitLab namespaced project paths can be one encoded segment. Use
`scope.pagination_link(&current_target, next_link)` for server-provided next-page
URLs: it validates the same HTTPS origin/port and API-path boundary and rejects
userinfo, fragments, backslashes, dot traversal (including nested encoding), and
ambiguous encoded paths. Neither method follows a page automatically. Provider
adapters must additionally preserve query fingerprints, native filters, and
repository/team/project semantics; URL-origin scoping is not a task-selection or
ownership mechanism.

`HttpRequest` provides fixed HTTP methods, JSON bodies, and a validated optional
GitHub API-version header. Workflow Python still sees only typed issue operations.
The transport rejects resolved credentials copied into targets, queries, JSON
values, or request bodies instead of posting substituted text. Authentication is
Bearer for GitHub, `token` for Gitea, `PRIVATE-TOKEN` for the initial GitLab PAT
contract, and the configured raw API-key/Bearer mode for Linear. Auth header values
are marked sensitive and are never copied into fake call records.

## Live policy and bounds

`HttpClient::live` is explicit; `with_backend` constructs the same bounded boundary
with an injected `HttpBackend`. There is no default live registry or fake fallback.
Custom backends are an explicit trust boundary: they must honor one-exchange,
verified-TLS and nonblocking-poll contracts. The cooperative deadline is not a
sandbox capable of interrupting a blocking or malicious custom implementation.
The locked live stack is reqwest **0.12.28**, rustls **0.23.49**, Tokio **1.48.0**,
and bundled webpki roots, using reqwest's selected ring backend. Cargo locks the
MSRV-compatible transitive versions. Rustls marks its classical-only ring provider
deprecated for lack of post-quantum algorithms; no post-quantum security is claimed.
The loopback fixture narrowly allows that deprecated provider constructor to match
the pinned client, never to disable certificate/hostname verification.

The live client uses verified HTTPS with certificate and hostname verification
always enabled. Host-owned additional DER trust roots may be supplied explicitly
through `live_with_additional_roots`; there is no insecure TLS option or workflow
CA setting. Native/environment certificate discovery, system proxies, automatic
Referer, cookies, compression/decompression, and TLS early data are not enabled.
Additional roots do not bypass hostname verification.

This initial backend intentionally uses **HTTP/1.1 only**, no idle connection pool,
`Connection: close`, and `reqwest::retry::never()`. The fresh-connection policy also
avoids lower-level stale pooled-connection replay. It never follows redirects,
retries HTTP statuses, retries protocol failures, or retries reads. DNS/TCP address
selection within a bounded connection attempt is not another HTTP exchange. There
is no HTTP/2-only-server compatibility promise in this backend.

`HttpLimits` defaults:

| Limit | Default |
| --- | --- |
| Overall exchange + streamed body deadline | 30 seconds |
| DNS/connect/TLS deadline | 5 seconds |
| Encoded request body | 1 MiB |
| Retained response body | 8 MiB |
| Retained response header data | 64 KiB / 128 fields |
| Request target | 8192 bytes |

Host values must be positive and timer/allocation-representable; workflow Python
cannot disable them. Header policy is checked after the HTTP codec parses its own
finite header buffer; the underlying HTTP/1 parser may impose a stricter count.
Content-Length is checked before reading and body chunks before appending. Empty
chunks cannot spin indefinitely; long ready streams yield cooperatively so the
overall deadline can run. Native query page bounds remain provider contracts. Shared [per-operation request
and per-connection concurrency budgets](issue-provider-safety.md) cover both native
transports.

## Evidence and raw-data boundary

`HttpError` retains only a closed kind, optional status, and `NotSent` versus
`MayHaveStarted`. It has no raw URL/header/body or underlying client error chain.
A returned response head or a lost/timed-out body cannot be downgraded to NotSent.
Redirects are refused with possibly-started evidence, not forwarded authorization.
A client cancellation/timeout cannot prove that a remote mutation was rolled back.

`HttpResponse` is transient raw status/header/body data and intentionally has no
Debug/Serialize dump. It is **not a durable issue receipt**. Adapters must classify
native responses (including GraphQL errors/success flags) and sanitize typed fields
before persistence. HTTP 200 alone is not domain success; 401/403/404/409/429 are not
fabricated empty collections. [Shared provider classification](issue-provider-safety.md)
checks these boundaries; provider-specific required-field decoding remains essential.

## Verification

`tests/issue_http.rs` covers fake requests, credential scoping, hostile pagination,
byte/header limits, partial and empty streams, deadlines, no live fallback, and no
status/redirect retries. In addition, disposable **loopback TLS fixtures** verify
untrusted certificates, hostname mismatch, explicit trust roots, real response
loss without replay for GET/POST, no connection reuse, refusal to contact a
redirect listener, streaming byte limits, and stalled TLS/body deadlines.

These fixtures use only fake credentials and contact no production service. They
are transport contract tests, **not** live tracker permission/account/topology
verification. The API behavior was checked against the pinned
[reqwest client builder](https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html)
and [never-retry policy](https://docs.rs/reqwest/0.12.28/reqwest/retry/fn.never.html).
