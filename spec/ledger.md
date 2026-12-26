# Decision, ledger, and explanation semantics v1

This document is normative for `decision.schema.json` and
`proto/fare_solver/v1/decision.proto`. A decision is a deterministic statement about fare
coverage and semantic accounting. It is not a payment-risk decision and does not instruct a gate
to open.

## Decision identity and ordering

`decision_id` is immutable and `account_version` identifies the canonical event-history head that
was evaluated. Digests use lowercase `sha256:` strings. `authored_policy_digest` identifies the
canonical authored policy, `compiled_ir_digest` identifies the executable IR,
`engine_artifact` identifies the exact engine artifact, and `price_epoch_digests` lists every
dynamic-price epoch read by the solve in ascending byte order.

Arrays with semantic set behavior are emitted in ascending UTF-8 byte order. Ledger entries remain
in causal order and use `entry_id` as the final deterministic tie-break. Explanation nodes are
emitted by ascending `node_id`. Child IDs are sorted by ID. The M1 root lists events in
canonical history order, ledger references in causal ledger order, and unique rules in
first-use order, as in `CF-SYS-HSL/ab-day-with-abc-single`.

Each ledger ID and each entitlement reference is unique within a decision. For M1, retain
the first grant's entry and entitlement IDs. Append `_2`, `_3`, … to both for subsequent
grants in purchase order. Number cap entries by service period starting with the second
period, even when the previous period only recorded progress. Number repeated fixed-name
flat debits the same way. These ordinals are computed after deduplication and canonical
ordering. They are local to the decision and must never serve as payment idempotency keys.

An M1 plan assigns one action to each boarding. Selected single tickets and day
passes can overlap. Assign a shared boarding to the action with the later
original start, then the greater canonical action ID. Anchor every purchase,
debit and grant at its first assigned boarding. Record the purchases in this
order. A later anchor preserves the service day for a pass and cannot shorten
a single ticket's remaining validity. The price must still cover every assigned
boarding. If removing a shared boarding leaves equally narrow zone rows with
conflicting prices, reject the ambiguous input. If the assigned scope requires
a different price, reject that policy profile. A positive charge always has an
exclusive boarding, since removing an entirely redundant charge would
improve the objective. A zero-cost action
with no assigned boarding produces no purchase.

An M1 reversal consumes its target debit once. Repeating the identical event
is idempotent under canonical deduplication. Two distinct reversal IDs for
the same debit are conflicting facts and must fail without a decision.
For independent single-ticket debits, number the ledger and plan in canonical
event order, including each reversal at its effective time. Its target must
precede it in that order. A reversal affecting a shared ticket, grant or period
requires repricing those dependent effects and is outside this M1 operation.

## Coverage and finality

- `covered`: every fare obligation has a legal covering action.
- `not_covered`: at least one obligation has no legal covering action; this is still an exact fare
  result.
- `incomplete`: declared source facts required by policy are not yet available.
- `provisional`: replay may revise the decision and its accounting effects.
- `finalized`: the policy lateness window has closed and ordinary replay no longer mutates the
  period.
- `revised`: a new immutable decision records an authorized correction to a finalized period.

Finalization never rewrites an earlier decision or journal entry. Revisions append compensating
entries and retain links to the rules and events that justify them.

## Ledger entry constants

The protobuf numeric values below are frozen for v1. JSON uses the exact lowercase names. Every
entry carries at least one `rule_id` and one `event_id`, including administrative entries whose
authorizing correction or cycle-boundary event supplies the event reference.

| Value | JSON constant | Semantics |
|---:|---|---|
| 1 | `debit` | Increases the passenger amount payable by the exact nonnegative `amount`. |
| 2 | `credit` | Decreases the passenger amount payable by the exact nonnegative `amount`. |
| 3 | `entitlement_grant` | Appends a product entitlement with the policy-derived validity interval. |
| 4 | `entitlement_expiry` | Records that a named entitlement ceased to cover obligations at its exclusive boundary. |
| 5 | `cap_progress` | Records exact progress of the declared metric and accrual basis toward a cap. |
| 6 | `cap_reached` | Records the threshold crossing and the declared C-05 action for a cap instance. |
| 7 | `product_replacement` | Replaces a held product with another policy-authorized product without mutating the old grant. |
| 8 | `incomplete_journey` | Records a J-05 incomplete-journey assessment or closure for later deterministic replay. |
| 9 | `manual_adjustment` | Appends an explicitly authorized signed monetary adjustment; it never edits another entry. |
| 10 | `clearing_allocation` | Allocates post-solve value between operators without changing the passenger total. |
| 11 | `period_finalization` | Records that a named window is closed after its declared lateness interval. |
| 12 | `period_revision` | Appends the exact monetary delta and references for a correction to a finalized period. |
| 13 | `tier_discount` | Records the exact monetary discount produced by a declared C-05 tier. |
| 14 | `deductible_progress` | Records exact progress toward a C-10 deductible before coverage begins. |

Amounts are integer minor units plus an uppercase ISO 4217 currency. A negative economic effect is
represented by entry type (`credit` versus `debit`), not by silently changing sign conventions.
`manual_adjustment` and `period_revision` may carry signed minor units because their type already
states that they are net deltas.

## Explanation graph

The explanation graph is a finite directed acyclic graph rooted at `root_node_id`. Every ledger
entry is referenced by at least one node that also reaches at least one policy rule and one source
event. Nodes use stable machine-readable `code` values; human-readable localization is outside the
canonical response. A conforming producer rejects cycles, missing node references, duplicate node
IDs, and orphan ledger entries rather than emitting a partial proof.

The example at `examples/decisions/all-ledger-types.json` contains one entry of every v1 ledger
type and one explanation node that links the complete delta to its rule and source event.

