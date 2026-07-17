# Fare Agent Interop Profile 1.0

## 1. Status and conformance language

The Fare Agent Interop Profile (FAIP) 1.0 is the normative application profile for exposing
fare-solver operations through Model Context Protocol (MCP) 2025-11-25 and Agent2Agent (A2A)
Protocol 1.0. The words **MUST**, **MUST NOT**, **SHOULD**, and **MAY** are to be interpreted as in
RFC 2119 and RFC 8174.

A conforming implementation MUST implement the protocol rules in this document, MUST publish the
checked catalog in [`catalog.json`](catalog.json), and MUST validate every typed value with the
referenced schema before acting. The machine-readable schemas are normative. If prose and a
schema disagree, an implementation MUST fail closed and report `internal`; it MUST NOT guess.

FAIP does not add fare semantics. Fare events, policies, decisions, explanations, and engine
requests remain defined by the existing JSON Schemas and `fare_solver.v1` protobuf messages. FAIP
references those definitions and MUST NOT fork, extend, or reinterpret their fields.

Normative upstream protocol references:

- [MCP 2025-11-25 specification](https://modelcontextprotocol.io/specification/2025-11-25/)
- [MCP lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
- [MCP tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)
- [MCP resources](https://modelcontextprotocol.io/specification/2025-11-25/server/resources)
- [MCP authorization](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)
- [A2A 1.0 specification](https://github.com/a2aproject/A2A/blob/main/docs/specification.md)
- [A2A 1.0 protobuf contract](https://github.com/a2aproject/A2A/blob/main/specification/a2a.proto)

## 2. Profile identifiers and media types

The profile version is `1.0`. Its A2A extension URI is
`https://fare-solver.org/faip/extensions/v1`. The complete media-type registry is the sorted
`media_types` array in `catalog.json`. Every registered type includes `version=1`; a missing or
unsupported version is an `unsupported_profile_version` failure.

JSON values whose digest or byte equality is part of the contract MUST be serialized using the
RFC 8785 profile in `spec/canonical-json.md`. A digest string is lowercase
`sha256:<64 lowercase hexadecimal digits>`. The digest covers the canonical bytes of the typed
payload only, not MCP JSON-RPC, A2A task, transport, free-text, or audit wrappers.

Protobuf payloads use deterministic protobuf serialization and are carried with the registered
`+protobuf` media type. Protobuf determinism does not make unknown fields authoritative: a
receiver MUST reject unknown or unsupported application fields at a JSON boundary and follow the
protobuf compatibility rules at a protobuf boundary.

## 3. Operation model

Every operation has exactly one class:

| Class | Side effects | Idempotency key | Account version |
|---|---|---|---|
| `read` | none | forbidden | not applicable |
| `compute` | none | optional canonical-digest cache key | not applicable |
| `account_mutation` | append-only account journal | required | catalog declares optional or required precondition |
| `privileged_control` | append-only control journal | required | not applicable |

The catalog row is the authority for the exact input schema, output schema, protobuf types,
scopes, errors, media types, and mapped domain operation. A tool or skill not present in the
catalog is outside this profile. Implementations MUST NOT infer an operation from a display name,
natural-language prompt, tool annotation, A2A metadata, or model output.

`read` and `compute` operations MUST NOT change durable state. An optional compute idempotency key
MAY select a byte-identical result cache but MUST NOT acquire authority or change semantics.
Observability records and bounded
caches MAY be written, but they MUST NOT change the result or account/control state. An
`account_mutation` MUST append immutable facts and MUST NOT overwrite history. A
`privileged_control` operation is limited to the upload, request, or publication operation named
in the catalog. FAIP deliberately exposes no approval, approval-self-service, or direct policy
activation operation.

## 4. Canonical request and outcome

At the application boundary, each invocation has:

- `profile_version`, fixed to `1.0`;
- a catalog `operation` name;
- a caller-generated opaque `invocation_id`;
- typed operation arguments validated against the catalog input schema;
- `request_digest`, computed from the canonical typed arguments;
- for mutations, an `idempotency_key` and any catalog-required `expected_account_version`.

The canonical outcome is [`envelope.schema.json`](envelope.schema.json) or the corresponding
`fare_solver.agent.v1.OperationEnvelope`. Exactly one of `success` and `failure` is present. A
failure MUST NOT contain partial success data. The `result_digest` covers the success payload or
canonical failure object. Protocol-specific wrappers MUST preserve the typed bytes and digest.

The canonical error codes are the sorted `error_codes` array in `catalog.json`. A catalog row
lists every error it can intentionally return. Invalid schemas or semantic validation failures
MUST include structured `issues`, using stable issue codes and JSON Pointers where applicable.
Human-readable messages are diagnostic only and MUST NOT be parsed as state or authority.

Unknown failures map to `internal`. Authentication failures map to `unauthorized`; insufficient
scope or tenant access maps to `forbidden`. An unsupported operation MUST be reported as
`unsupported_operation`, never silently routed to a similar tool.

## 5. MCP binding

### 5.1 Negotiation

The client sends `protocolVersion: "2025-11-25"` in `initialize`. A conforming server returns the
same version and advertises the capabilities used by its catalog. If it returns another version,
the client MUST disconnect unless it independently implements that version. Streamable HTTP
requests after initialization MUST carry `MCP-Protocol-Version: 2025-11-25`. A missing header may
be handled only as MCP's documented compatibility fallback; any other unsupported value receives
HTTP 400 and a canonical `unsupported_protocol_version` failure.

FAIP version negotiation is independent. The client supplies or selects profile `1.0`; a server
MUST NOT treat a compatible MCP version as proof that the FAIP profile is compatible.

### 5.2 Tool discovery and invocation

`tools/list` MUST expose every catalog tool exactly once and no unprofiled tool under a `fare.`
name. `name`, `description`, `inputSchema`, and `outputSchema` MUST be present. `inputSchema` is the
dereferenced catalog input schema. `outputSchema` is the canonical envelope schema specialized so
that a success `payload` uses the catalog output schema and a failure code belongs to that tool's
`canonical_errors`. Neither schema may weaken `required`, `additionalProperties`, formats, or
numeric bounds. Pagination MUST be deterministic.

`tools/call` arguments are validated before authorization-sensitive execution. On success the MCP
result MUST contain `structuredContent` equal to the canonical success envelope and content with
the registered media type. If textual content is included for accessibility, it is
non-authoritative. The server MUST validate `structuredContent` against `outputSchema` before
returning it. Application failure uses `isError: true` and a canonical failure envelope;
JSON-RPC errors remain reserved for MCP protocol failures.

Tool annotations, descriptions, icons, titles, and all other MCP metadata are untrusted display
data. They MUST NOT select a tenant, scope, operation, policy, event, account, evaluation time, or
field in `SolveRequest`.

### 5.3 Resources

`resources/list` MUST expose the catalog resource templates with their registered media types.
Resource URIs have the form `fare://v1/<kind>/<opaque-reference>`. References are opaque,
tenant-scoped identifiers: clients MUST NOT construct filesystem paths, SQL fragments, or network
locations from them. Servers MUST bound every resource read and MUST reject traversal, wildcard,
recursive, or unbounded enumeration attempts.

`resources/read` returns exactly the registered media type and bytes for the authorized resource.
Decision JSON bytes MUST be the canonical decision bytes produced by the solver boundary. The
MCP layer MUST NOT reformat, summarize, round, enrich, or reorder them. A separate text summary,
if offered, is non-authoritative and not the decision resource.

## 6. A2A binding

### 6.1 Agent Card and negotiation

The Agent Card is published at `/.well-known/agent-card.json` and validates against
`discovery.schema.json#/$defs/a2aAgentCard`. Each supported interface declares
`protocolVersion: "1.0"`. HTTP requests carry `A2A-Version: 1.0`.

The Agent Card declares the FAIP extension URI with `required: true`. A client sends the same URI
in `A2A-Extensions`. A server rejects a missing required extension or any unsupported A2A version
before processing a message. A2A task, message, and extension version negotiation MUST NOT be
used to downgrade FAIP schema or authorization rules.

### 6.2 Skills, parts, and artifacts

There is exactly one A2A skill for each catalog tool. Its `id` is `a2a_skill_id`; its input and
output modes are the catalog media types. The full skill mapping in `catalog.json` repeats the
operation class, schemas, scopes, side effects, idempotency, account-version policy, and errors so
discovery can be checked without prose inference.

A request uses the A2A 1.0 Data Part shape `{ "data": ..., "mediaType": ... }` and validates
against `a2a-extension.schema.json#/$defs/typedDataPart`. The FAIP extension data identifies the
skill and catalog operation. Tenant identity, bearer tokens, approvals, or scope assertions MUST
NOT be placed in the Data Part or metadata.

A completed result is an Artifact, not an assistant Message. The artifact validates against
`a2a-extension.schema.json#/$defs/artifact`; its File Part carries `raw`, `filename`, and
`mediaType`. `raw` is base64 of the exact canonical result bytes. A Message may explain progress
or failure for a person but MUST NOT be treated as the result. Task state `completed` is valid
only after a validated Artifact is attached. Failed, canceled, and rejected tasks carry the
canonical failure outcome and no success artifact.

A2A context IDs, task IDs, message IDs, labels, metadata, and free text are correlation or display
data only. They MUST NOT enter `SolveRequest`, fare-domain objects, authorization decisions, or
digest input.

## 7. Idempotency and concurrency

Mutation idempotency is keyed by `(credential tenant, operation, idempotency_key)`. The server
stores the request digest and terminal canonical outcome with the append-only mutation record.

- First use with a valid key executes at most once and records the outcome.
- A duplicate key with the same request digest returns the byte-identical recorded outcome and
  performs no new mutation.
- A duplicate key with a different request digest returns `idempotency_conflict` and performs no
  mutation.
- A missing key returns `idempotency_key_required` and performs no mutation.

Keys are opaque, MUST NOT contain credentials or payment data, and SHOULD have at least 128 bits
of caller-generated entropy. Audit records contain only a cryptographic digest of the key.

When an operation declares an account-version precondition, it is compared atomically with the
append. A mismatch returns `account_version_conflict`, including the current version only when the
caller is authorized to read it. Required preconditions cannot be omitted. Idempotency is checked
in a way that permits a legitimate replay of an already committed identical request to retrieve
its recorded outcome, even if the account has since advanced.

## 8. Authorization and tenant isolation

Tenant identity comes only from verified credentials at the protected-resource boundary. Account
references, MCP arguments, resource URIs, A2A parts, Agent Cards, annotations, metadata, and
natural language can never assert or override a tenant. Every resource and mutation lookup is
scoped by the credential-derived tenant before existence is disclosed.

Access tokens MUST be audience-bound to the FAIP server, validated for issuer, signature,
audience, expiry, and the catalog-required scopes, and MUST NOT be passed through to another
service. A downstream call uses a separately obtained, correctly scoped token or service
credential. Tokens and raw credentials MUST NOT appear in messages, resources, artifacts,
operation payloads, logs, errors, digests, or audit records.

Privileged-control requests obey the established human or two-person approval workflow outside
the agent protocol. The requesting principal cannot approve its own request. Agent execution can
submit a request or publish an independently approved price epoch only through catalog tools; it
cannot manufacture an approval, change approvers, reduce quorum, or directly activate policy.
Failures use `approval_required` or `approval_separation_violation` and append an audit fact.

No payment-card data is accepted anywhere in FAIP. Implementations MUST reject likely PAN, CVV,
track data, raw authentication secrets, or equivalent payment credentials before persistence and
MUST redact them from diagnostics. Account references are opaque non-payment identifiers.

## 9. Discovery and compatibility

The canonical discovery schemas are in [`discovery.schema.json`](discovery.schema.json). A client
MUST compare discovered tool and skill names, schemas, versions, extension URI, media types, and
required scopes against the profile it implements. It MUST fail closed on an incompatible or
incomplete row.

Within profile 1.0, additive catalog tools are not automatically enabled: clients act only on
tools they explicitly recognize. Existing schema constraints, error meaning, operation class,
side effects, idempotency, account-version rules, and protobuf field numbers MUST NOT change.
Breaking changes require a new FAIP major version and extension URI. Released protobuf numeric
values and field numbers are never reused.

## 10. Audit and privacy

Every terminal invocation, including rejected validation and authorization attempts, appends one
record conforming to [`audit.schema.json`](audit.schema.json) or
`fare_solver.agent.v1.InvocationAudit`. The audit record binds credential-derived identity hashes,
protocol/profile versions, operation class, invocation and payload digests, granted scopes,
idempotency/account-version facts, approval reference hash, correlation hashes, trace ID, and
terminal outcome.

Audit is append-only and immutable. It stores digests of credentials, idempotency keys,
approvals, session/task/message IDs, and client identities, never the raw values. It MUST NOT
contain prompts, chain-of-thought, model reasoning, access tokens, natural-language bodies,
payment data, or complete fare payloads. Audit timestamps describe protocol execution and MUST
NOT enter engine evaluation.

## 11. Limits, cancellation, and exactness

Servers MUST enforce declared maximum bytes, collection sizes, page sizes, task duration, and
concurrency before allocation or execution. Cancellation is cooperative and returns `canceled`
only if no terminal outcome exists. A committed mutation cannot be rolled back or relabeled as
canceled; its recorded outcome is returned. Deadline expiration follows the same rule.

FAIP never permits approximate fares, silent truncation, lossy numeric conversion, float money,
or model-generated replacement fields. An implementation either returns a schema-valid,
byte-preserving exact outcome or a loud canonical failure.
