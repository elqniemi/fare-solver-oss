# Canonical fare events v1

**Status:** normative for J-01, P-04, P-05, P-10, and P-11.

The canonical event is an immutable fact supplied to deterministic replay. Its JSON form validates
against `fare-event.schema.json`; its protobuf form is `fare_solver.v1.FareEvent`. Both forms carry
the same envelope and event-specific facts. Protobuf producers must set exactly one `detail` arm,
must set the matching non-`UNSPECIFIED` `event_type`, and must satisfy every constraint in this
document that protobuf wire types cannot express.

Tenant identity is derived from authenticated credentials outside this contract. Events contain an
opaque `account_ref`, optional opaque `credential_ref`, and optional ordered `rider_slot_refs`;
they never contain tenant identifiers, payment-card data, names, email addresses, or other payment
data.

## Envelope and event vocabulary

Every event has a schema version, globally unique event ID, account reference, event type,
occurrence timestamp, source ID, source-local sequence, and type-specific data. `occurred_at` and
every validity timestamp are RFC 3339 strings with an explicit `Z` or numeric UTC offset. The
source sequence is an unsigned integer; gaps are permitted and a lower sequence arriving later is
a late event, not an error.

| Event type | Required event-specific facts | Semantics |
|---|---|---|
| `tap_in` | `kind` | Entry into a service that reconstructs legs from entry/exit pairs. |
| `tap_out` | `kind` | Exit from a paired service; may carry exact P-04/P-05 observations. |
| `validate` | `kind` | Single-tap boarding or validation. |
| `inspection` | `kind`, `outcome` | Onboard or station inspection, including an explicit penalty outcome. |
| `preselected_zone_purchase` | `kind`, `product_ref`, `selected_zone_refs`, `quantity` | Purchase whose travel zones were selected before use. |
| `purchase` | `kind`, `product_ref`, `quantity` | Purchase of one or more product units. |
| `reversal` | `kind`, `target_event_id`, `reason_code` | Negates the target through replay without mutating it. |
| `correction` | `kind`, `target_event_id`, `replacement_event_id`, `reason_code` | Supersedes target facts with a separately journaled replacement event. |
| `imported_entitlement` | `kind`, entitlement/product refs, half-open validity | Imports an externally established entitlement; it is never inferred by the solver. |
| `cycle_boundary` | `kind`, `cycle_ref`, `boundary` | Supplies a per-account W-08 billing-cycle opening or closing boundary. |
| `price_epoch_reference` | `kind`, `price_epoch_digest` | Makes signed, content-addressed P-10 price data available to replay. |

`service.distance` is a nonnegative integer and explicitly declares `metre` plus its provenance.
`service.stop_sequence` carries integral origin/destination sequence numbers and the authoritative
charged stop count. A `quoted_price` is an authoritative P-10/P-11 offer: amount and currency are
both required, the amount is nonnegative integer minor units, and its validity is half-open
`[valid_from, valid_until)`. No monetary field has a default.

After schema validation, semantic validation also requires:

- every interval has `valid_from < valid_until` after conversion to instants;
- a quote is valid at `occurred_at`, its `product_ref` equals a purchase payload's product when
  attached to a purchase, and any epoch digest is available and signature-verified;
- correction target and replacement IDs differ from each other and from the correction ID;
- reversal/correction targets and replacements resolve within the same account;
- a multi-rider purchase quantity equals the number of attached `rider_slot_refs`;
- service observations use a policy-declared source and are internally consistent with the pinned
  network data when that source is `network_table`;
- arrays documented as canonical sets are duplicate-free and sorted by ASCII identifier bytes
  before protobuf serialization.

## Canonical ordering

Validation and deduplication happen before sorting. Events are then ordered by the following tuple,
ascending. All identifiers are ASCII by schema, so byte order is identical across supported hosts.
The complete event-priority table is part of the compiled policy; compilation fails if a reachable
event type has no priority or two declarations for the same type conflict.

| Position | Ordering key | Rule | Example |
|---:|---|---|---|
| 1 | occurrence instant | Parse `occurred_at` and compare UTC seconds then nanoseconds, not timestamp text. | `08:00:00+02:00` sorts equal at this position to `06:00:00Z`. |
| 2 | policy event priority | Compare the signed integer priority compiled for `event_type`. | If a policy maps `tap_out` to `20` and `reversal` to `90`, the tap-out sorts first at the same instant. |
| 3 | `source.source_id` | Compare ASCII bytes lexicographically. | `gate_test_a` sorts before `gate_test_b`. |
| 4 | `source.source_sequence` | Compare as an unsigned 64-bit integer. | Sequence `41` sorts before `105`, even when `105` arrived first. |
| 5 | `event_id` | Compare ASCII bytes lexicographically as the final total-order key. | `evt_test_01` sorts before `evt_test_02`. |

In pseudocode, the key is
`(instant(occurred_at), policy_priority(event_type), source_id, source_sequence, event_id)`.
Replaying the same accepted event set therefore produces the same order regardless of ingestion
order. An event inserted before the current replay point invalidates snapshots after that insertion
point; it is never silently appended at the end.

## Deduplication and quarantine

Quarantine is a loud, durable exclusion from solver input. It records the reason and a digest of
the submitted bytes; raw submitted data is retained only under the deployment's sensitive-data
policy. A quarantined item cannot affect a decision. It is either released after its dependency is
validated or rejected by an explicit operator/client action. No fallback event is synthesized.

| Condition | Result | Example |
|---|---|---|
| Unsupported schema version or JSON/protobuf constraint failure | Quarantine before journal append. | An event with `schema_version: "2"` is excluded by a v1-only engine. |
| Missing or offset-less occurrence/validity timestamp | Quarantine before journal append. | `2026-03-10T09:00:00` has no `Z` or numeric offset. |
| Existing `event_id` with byte-identical canonical content | Treat as an idempotent duplicate; do not append or replay. | A retry sends `evt_test_01` with identical content. |
| Existing `event_id` with different canonical content | Quarantine as an ID collision. | A retry changes the stop on `evt_test_01`. |
| Existing `(account_ref, source_id, source_sequence)` assigned to another event ID | Quarantine as a source-sequence collision. | `gate_test_a` sequence `41` names both `evt_test_01` and `evt_test_09`. |
| Reversal/correction target or correction replacement not yet present | Quarantine as pending dependency; re-evaluate when that account receives the referenced event. | A correction naming `evt_test_replacement_02` arrives before that replacement. |
| Referenced price epoch unavailable, digest-mismatched, unsigned, or signature-invalid | Quarantine as a price-data dependency failure. | An event references `sha256:aaaa…` but supplied epoch bytes hash to `sha256:bbbb…`. |
| Reference resolves to a different account | Quarantine as a cross-account reference violation. | An account `acct_test_a` reversal targets an event owned by `acct_test_b`. |

A new event with a previously unseen source sequence is accepted even if the sequence is below the
largest sequence already observed or leaves a gap. Such an event is late/out of order and triggers
canonical replay. This distinction preserves exact replay while still detecting source identity
collisions.

## Examples and compatibility

`examples/events/valid/` contains every J-01 event type plus a second quoted purchase covering the
P-10/P-11 attachment. `examples/events/invalid/` contains inputs that must fail validation. Run
`python scripts/validate-event-examples.py` after installing `spec/tests/requirements.txt`.

Version 1 protobuf field numbers and enum numeric values are permanent. Fields may be added
compatibly, but existing meanings may not change. JSON additions require a schema version that
keeps `additionalProperties: false` meaningful to security-sensitive writers. Breaking protobuf
changes are checked against `buf-breaking-baseline.binpb`.
