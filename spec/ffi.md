# Engine boundary contract v1

**Status:** normative for the native C ABI, WebAssembly ABI, and protobuf engine protocol.

The engine boundary is one pure operation:

```text
fare_solver.v1.SolveRequest bytes -> fare_solver.v1.SolveResponse bytes
```

The same protobuf messages are used by the Rust-native engine, C ABI, Wasm module, CLI, Python
bindings, and the cloud wazero host. The boundary performs no filesystem, network, environment,
wall-clock, or random access. Evaluation time and every content-addressed dependency are explicit
request fields.

## Protobuf messages

`spec/proto/fare_solver/v1/engine.proto` defines the boundary. A request contains:

- boundary schema and ABI versions plus a caller-generated correlation ID;
- compiled policy IR, authored/compiled digests, policy schema version, and pinned tzdb version;
- the complete immutable canonical event history;
- an optional opaque previous snapshot;
- an explicit offset-bearing RFC 3339 evaluation time;
- every referenced signed price epoch, ordered by digest bytes; and
- the exact execution profile requested by the host.

A response echoes the request ID when it was decodable and contains exactly one of `Decision` or
`EngineError`. An error response never carries a partial decision or snapshot. A successful
decision contains the next opaque snapshot in `Decision.snapshot`.

Request parsers accept protobuf fields in any wire order and preserve repeated-field order. They
reject malformed wire data, duplicate singular fields, invalid UTF-8, unsupported versions, and
unknown enum numeric values that affect execution. Unknown fields are ignored only within the same
ABI major, so additive minor-version messages remain readable. Engine-produced responses use the
canonical protobuf encoding required by conformance: fields in ascending field-number order,
minimal varints, packed encoding where declared, no unknown fields, and repeated values in their
documented canonical order. Maps are not used in boundary messages.

Before solving, the engine validates every declared digest, policy certificate, event, snapshot,
price epoch, timestamp offset, profile bound, and cross-reference. It does not approximate or
silently discard invalid input.

## Stable numeric error taxonomy

The following values are frozen across protobuf, C, Wasm, and Python. Released values are never
renumbered or reused. A removed category is reserved under its original number; a new category gets
a new number. `0` is the C/Wasm call-success value and is invalid as `EngineError.code`.

| Number | Constant | Meaning |
|---:|---|---|
| 0 | `FARE_ERROR_CODE_UNSPECIFIED` | No error category; boundary call success. |
| 1 | `FARE_ERROR_CODE_INVALID_ARGUMENT` | Invalid pointer, length, required field, or call argument. |
| 2 | `FARE_ERROR_CODE_INVALID_PROTOBUF` | Malformed `SolveRequest` protobuf bytes. |
| 3 | `FARE_ERROR_CODE_UNSUPPORTED_ABI_VERSION` | Unsupported ABI major or required minor. |
| 4 | `FARE_ERROR_CODE_UNSUPPORTED_SCHEMA_VERSION` | Unsupported request, policy, event, decision, or snapshot schema. |
| 5 | `FARE_ERROR_CODE_POLICY_INVALID` | Invalid policy IR or complexity certificate. |
| 6 | `FARE_ERROR_CODE_POLICY_DIGEST_MISMATCH` | Policy bytes do not match a declared digest. |
| 7 | `FARE_ERROR_CODE_PRICE_EPOCH_MISSING` | A required price epoch was not supplied. |
| 8 | `FARE_ERROR_CODE_PRICE_EPOCH_INVALID` | Epoch digest, signature, schema, or validity failure. |
| 9 | `FARE_ERROR_CODE_EVENT_INVALID` | Canonical event schema or semantic failure. |
| 10 | `FARE_ERROR_CODE_SNAPSHOT_INVALID` | Snapshot version, digest, or structure failure. |
| 11 | `FARE_ERROR_CODE_OUT_OF_PROFILE` | Certified exact-execution profile exceeded. |
| 12 | `FARE_ERROR_CODE_FUEL_EXHAUSTED` | Deterministic host instruction budget exhausted. |
| 13 | `FARE_ERROR_CODE_MEMORY_LIMIT_EXCEEDED` | Certified or host memory limit exceeded. |
| 14 | `FARE_ERROR_CODE_ARITHMETIC_OVERFLOW` | Checked money, count, duration, or calendar arithmetic overflow. |
| 15 | `FARE_ERROR_CODE_INTERNAL` | Invariant failure contained at the boundary. |

`EngineError.issues` is sorted by `(json_pointer, event_id, rule_id, code, message)`, treating an
absent optional value as the empty byte string. Messages are diagnostics, not stable API keys;
callers branch only on numeric error and issue codes. Diagnostics must not contain raw credential
references, payment data, secrets, or unredacted mobility history.

## Native C ABI

The public C11 header is `spec/include/fare_solver.h`. All lengths are byte counts. Input remains
owned by the caller for the duration of a call. Output is allocated by the library as one boxed byte
slice and must be released exactly once with `fare_solver_buffer_free` from the same loaded library.
The free function accepts `NULL` and resets a non-null buffer to `{NULL, 0}`.

```c
uint32_t fare_solver_abi_version(void);

fare_error_code_t fare_solver_solve(
    const uint8_t *request_ptr,
    size_t request_len,
    fare_solver_owned_buffer_t *out_response);

void fare_solver_buffer_free(fare_solver_owned_buffer_t *buffer);
```

`fare_solver_abi_version` returns `(major << 16) | minor`. `fare_solver_solve` initializes
`out_response` to `{NULL, 0}` before reading the input. A return of `FARE_SOLVER_OK` means the output
owns a serialized `SolveResponse`; callers must still inspect its `outcome`, which may be
`EngineError`. A nonzero return means the boundary could not serialize a response and leaves the
output empty. Examples are an invalid output pointer, allocation failure, or contained panic.

`request_ptr` must be non-null and `request_len` must be nonzero. `out_response` must be non-null,
must not overlap the request, and must not already own a buffer. Inputs larger than the certified
host limit fail before decoding. Every exported function is reentrant and has no shared mutable
solver state. Concurrent calls may use different threads; a buffer is owned by only one caller.
No Rust panic or C++ exception may cross the ABI.

## WebAssembly ABI

The Wasm artifact targets `wasm32-unknown-unknown`, exports linear memory as `memory`, imports no
WASI or host I/O functions, and exports exactly the following boundary functions in addition to
compiler/runtime internals explicitly allowlisted by the release manifest:

```text
fare_solver_abi_version() -> i32
fare_solver_alloc(length: i32) -> i32
fare_solver_solve(request_ptr: i32, request_len: i32, result_ptr: i32) -> i32
fare_solver_buffer_free(ptr: i32, length: i32)
```

All `i32` pointers and lengths are interpreted as unsigned 32-bit values. Offset zero is reserved
as allocation failure. `fare_solver_alloc(0)` returns zero. The host allocates request storage and
an eight-byte result slot, copies the protobuf request, then calls `fare_solver_solve`. The request
and result ranges must be in bounds, non-overlapping, and stable for the call.

Before decoding, `fare_solver_solve` writes two little-endian zero `u32` values to the result slot.
On return `0`, the result slot contains `(response_ptr, response_len)` as two consecutive
little-endian `u32` values and the pointed-to bytes are a serialized `SolveResponse`. The host frees
the request, result slot, and response with their exact original lengths. On a nonzero return the
result slot remains zero and no response buffer is owned. Traps, memory growth failure, fuel
exhaustion, and host cancellation are mapped to the same frozen taxonomy by the embedding layer;
they never become a partial decision.

The host verifies the engine artifact digest before instantiation, checks ABI compatibility before
allocating, applies memory/fuel limits from the certified profile, and permits at most one active
call per Wasm instance. Instances may be pooled only after all owned buffers are freed and memory is
returned to the runtime-defined clean state.

## Versioning and compatibility

There are three independent identities:

- engine semantic version, reported in every `Decision`;
- boundary message `schema_version` (`"1"` for this contract); and
- packed C/Wasm ABI `(major, minor)`, initially `(1, 0)`.

An ABI major changes only for incompatible function signatures, ownership rules, memory layout, or
protobuf interpretation. A minor may add optional protobuf fields, new exports, or new error values
without changing existing behavior. A host accepts an engine when majors match and the engine minor
is greater than or equal to the host's required minor. `SolveRequest.abi_major` must match exactly;
`SolveRequest.abi_minor` is the caller's minimum required minor.

Within schema version 1, protobuf changes are additive: existing field numbers and enum numbers are
immutable, field names and meanings do not change, and removed fields are reserved. Breaking
protobuf changes require a new schema and ABI major. Error numbers follow the stricter frozen rule
above even across ABI majors. Every engine artifact, header, generated binding, and Wasm module in
one release carries the same semantic version and ABI constants.

The Buf breaking baseline gates protobuf compatibility. The C smoke test freezes declarations,
widths, ABI constants, and error numbers under `-std=c11 -Wall -Werror`. The error-code consistency
test compares protobuf, C, and this document.
