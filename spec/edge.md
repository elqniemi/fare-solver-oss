# Stateless boarding quotes v1

The edge host evaluates a complete, single-account history against a pinned M1 policy.
This contract extends the embedding options for J-01 single-tap validations and uses
the existing [event](events.md) and [Decision](decision.schema.json) formats. It does
not change the protobuf ABI, the existing JSON Schemas or any fare rule.

The [OpenAPI 3.1 contract](edge.openapi.json) describes the two worker endpoints.
Keep `fare-event.schema.json` and `decision.schema.json` beside it for offline use.
The [worker](../tools/edge/README.md) listens on loopback over HTTP/1.1. Put remote
traffic behind an authenticated TLS gateway. Compare the digest from `GET /healthz`
with the trusted deployment pin before routing requests. The gateway handles overload.

## Request

Supply one UTF-8 JSON object, up to 128 KiB, using the [integer-only JSON profile](canonical-json.md).
Duplicate object keys and unknown fields are invalid. The four required fields are

| Field | Meaning |
| --- | --- |
| `request_id` | Stable, opaque retry ID. Use 1–128 ASCII letters, digits, hyphens or underscores. |
| `compiled_ir_digest` | The exact active FSIR digest returned by `fare policy digest`. |
| `evaluation_time` | RFC 3339 instant with a known offset and up to nine fractional digits. Keep this fixed on retry. |
| `events` | 1–128 complete [FareEvent](fare-event.schema.json) objects, including any repeated submissions. |

Send one `Content-Length` matching the UTF-8 byte count, without content or transfer
encoding. Use `validate` events for one rider on one account. Omit `rider_slot_refs`,
`quoted_price`, external price epochs, distance and stop-count observations.
Provide every zone traversed for zone-based policies in sorted, unique order.
Include the mode when eligibility rules use it.
A source sequence belongs to one event ID. Identical repeated events are deduplicated.
Conflicts, unknown products, missing fare inputs and unsupported event kinds fail closed.

## Result and replay

`POST /v1/solve` accepts `application/json` and returns the canonical Decision bytes
with status 200. All decisions are **provisional**. A request ID identifies the immutable
input at the sender. The engine is stateless and has no financial side effects. HTTP
failures never carry a decision. A policy mismatch needs the original pinned worker,
invalid input needs correction, and overload allows retry with the same bytes.

Keep an encrypted local copy until the receiving worker returns byte-identical output.
If the sender cannot read the full history or verify its active policy, hold the request
at its source. A valid local history may still lack events recorded elsewhere during an
outage. An account system must deduplicate and replay the merged history before final
settlement. A matching replay proves agreement on one input, not global completeness.

## Applicable times and policy support

The evaluation instant must be at or after the last boarding. For a planning quote
use the end of the planned journey, with an explicit UTC offset. Compare J-03 windows
as half-open intervals on the UTC timeline at full timestamp precision, including
fractional seconds. Replaying a request uses its original evaluation instant.

A worker can serve one free transfer rule anchored at first validation, one service-day
window without extensions, and a single fare-account spend cap with a day grant.
Different transfer prices, multiple transfer or cap rules, return-trip restrictions,
route-change requirements and conditional accrual outside this profile are unsupported.
A capped policy uses one paid single and one day pass. Accrual, benefit and pass
eligibility must include the paid single's scope.
An uncovered journey is a rejected boarding request. When the exact search budget
is exhausted, no price is issued.

When a paid single triggers a grant, the single retains its own transfer window.
Using an existing day grant does not purchase a single and cannot start or renew a
transfer window. The grant expires at the exclusive service-day boundary. A genuine
paid transfer can remain valid past that boundary. In this profile each purchasable
pass and each capped single with transfers must have one price over its eligible zones.
Zone-priced versions of these products must declare the full eligible zone set.
Only a pass may specify a service-day validity window.
Before reaching the cap, choosing to buy a ticket during a transfer window can
cost less across the boundary. The [cap selection rule](policy-ir.md#spend-caps-with-single-ticket-transfers)
compares both choices. A grant may cover a wider zone set than the paid single.
