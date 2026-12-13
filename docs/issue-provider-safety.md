# Shared provider safety and budgets

`issues::integrations::TrackerIntegrations` composes only explicitly supplied named
`TrackerAdapter` objects with the **frozen** connection settings. There is no Default,
production registry, credential discovery, setup action, or fake-to-live fallback.
No concrete provider adapter is implemented by this layer. The embedding chooses
its adapters and their transport capabilities; a missing/mismatched binding fails
before any adapter/native call instead of acting as a provider-wide unsupported stub.

Each operation rechecks concrete request/connection fingerprints, primary target
scope/provider, contract schema, and request credential rejection. HTTP clients must
match the exact named connection fingerprint, not just a similar URL. Native ports
must match the exact local connection. The supplied adapters are trusted Rust code,
not untrusted plugins sandboxed by these wrappers: custom adapters must use the
context's bounded I/O methods and native codecs rather than bypass them.

## Bounds

| `IntegrationLimits` | Default |
| --- | --- |
| Active adapter operations per named connection | 4 |
| Native requests per logical operation, including metadata/verification | 16 |
| Whole operation, including capacity wait | 30 seconds |
| Bounded explicit cancellation wait | 5 seconds |

Limits must be finite, positive, and representable. Named connections have separate
semaphores, shared across callers of the same integration object. This is local
client concurrency, not a bound on remote work after a lost response, distributed
ownership, or a global limit across separately constructed embedding services.
The runner's independent global capacity and unresolved-send barriers still apply.

`OperationBudget` shares one absolute deadline and request counter across HTTP and
native subcalls. Metadata reads consume it. A logical read cannot grant a mutation;
a logical mutation grants at most **one** native mutation. Follow-up reads can
verify a mutation, but cannot authorize replay. Rejected writes do not reset their
grant. Native subcall IDs retain run/visit/operation identity plus a bounded sequence.
A second write, failed follow-up, or exhausted budget after a mutation grant is
uncertain, never a fabricated no-effect failure. Expiry while still waiting for
connection capacity is a known local limit failure, without calling the adapter.
An entered adapter timeout/error requests bounded cancellation and retains
uncertainty; the native port independently retains unresolved scope capacity.

## Classification, not success inference

`issues::classification` distinguishes complete response decoding from outcomes:

- HTTP 2xx only authorizes native body decoding. It does not imply domain success
  or an empty collection. Every provider codec must check required typed fields.
- 401/403 preserve authentication/permission categories. 403 with Retry-After and
  429 preserve throttling; no delay/retry happens automatically. 404 means missing
  **or inaccessible**, never global absence. 409 preserves conflict.
- Those statuses cannot erase a prior mutation's unresolved effects. Ambiguous
  mutation statuses (including 5xx), malformed/missing mutation evidence, and
  possibly-sent transport failures require reconciliation, not retry or routing.
- GraphQL HTTP 200 still requires valid, duplicate-key-free JSON, no operation errors,
  object data, and the requested mutation payload's `success: true`. Native required
  issue/comment/relation IDs are additional codec checks. Query partial data is not
  returned as a complete successful page. Mutation partial errors, false/missing
  success flags, or missing data remain uncertain. With no data, explicit GraphQL
  authentication/permission/throttling/parse/validation rejections retain categories.

Only selected bounded diagnostic messages/codes are retained, not raw body/header
or client-error dumps. Actual resolved credentials are scrubbed before diagnostics
are bounded to 64 KiB; oversized optional codes are dropped. This ordering prevents
truncation from leaving a prefix of a credential behind. Typed result sanitization
also checks nested keys/values and ambiguous redaction. The execution mux rechecks
pre-sanitized adapter results using the actual call credential and preserves an
already-true redaction marker. Raw result types have no transport dump serialization.

`tests/issue_provider_safety.rs`, `tests/issue_provider_safety_extra.rs`, and the
sanitized-result cases in `tests/issue_dispatch.rs` exercise these boundaries with
fake adapters/transports. They do not verify a live provider, installed tool,
permission tier, account, server topology, or harness.

See [HTTP policy](issue-http-transport.md) and [native-process prerequisites](issue-native-process.md).
