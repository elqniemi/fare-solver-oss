# Stateless boarding quotes v1

The edge host evaluates a complete, single-account history against a pinned M1 policy.
This contract extends the embedding options for J-01 single-tap validations and uses
the existing [event](events.md) and [Decision](decision.schema.json) formats. It does
not change the protobuf ABI, the existing JSON Schemas or any fare rule.

## Request

Supply one UTF-8 JSON object, up to 128 KiB, using the [integer-only JSON profile](canonical-json.md).
Duplicate object keys and unknown fields are invalid. The four required fields are

| Field | Meaning |
| --- | --- |
| `request_id` | Stable, opaque retry ID. Use 1–128 ASCII letters, digits, hyphens or underscores. |
| `compiled_ir_digest` | The exact active FSIR digest returned by `fare policy digest`. |
| `evaluation_time` | Explicit RFC 3339 instant with offset. Keep this fixed on retry. |
| `events` | 1–128 complete [FareEvent](fare-event.schema.json) objects, including any repeated submissions. |

Use `validate` events with one rider, one account, no attached price quote and no
external price epochs. Provide every zone traversed for zone-based policies in sorted,
unique order. Include the mode or route when eligibility or transfer rules use it.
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
