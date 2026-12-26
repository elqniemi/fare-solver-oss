# Compiled policy IR v1

The M1 policy compiler accepts the authored JSON data model from `policy.schema.json`. JSON and
YAML source are decoded strictly according to `canonical-json.md`; comments and formatting do not
enter either digest. Compilation is pure and receives source bytes and an explicit source format.

## M1 semantic profile

The `real-time-m1` profile supports:

- P-01 flat integer-minor-unit base prices;
- P-02 `highest_zone` prices over explicit zone sets;
- single and pass products with explicit priority and eligibility matchers;
- W-01 service-day windows with all explicit W-12 extension fields;
- C-05 fixed spend caps whose action is `grant_product`;
- J-03 fixed-duration transfers anchored at first validation, with `set_price` discounts; and
- single-tap leg reconstruction, boarding pricing, rejected incomplete journeys, and split
  stopovers.

Every other valid authored construct fails compilation with `UNSUPPORTED_FEATURE`, its exact JSON
pointer, and the relevant taxonomy ID. The compiler never drops or approximates a construct.
Malformed values and semantic reference failures use stable issue codes and JSON pointers. All
issues are returned in pointer/code order.

The M1 solver checks executable terms before pricing any boarding, including
for direct JSON, protobuf and Python calls. A compiled policy can describe
more than the solver can execute. A boarding policy can have at most one
unextended service day and one unrestricted free transfer rule. Paid transfers,
return-trip restrictions and route-change requirements return `OUT_OF_PROFILE`.
For example, charging a second 300-unit single when a transfer costs 100
would overstate the two-ride total by 200. No decision is issued in that case.
See the [boarding profile](edge.md#applicable-times-and-policy-support).

Candidate product priority is compared as an ascending integer: a lower value wins. Equal priority
continues to the canonical-ID component of the solver objective.

For P-02 `highest_zone`, the applicable price is the smallest zone set
covering all of the ticket's validations. If several such sets have the
same minimum size and different prices, the schedule is ambiguous for
that input. Stop with a typed policy error. A product without a covering
row is unavailable for that journey. Other eligible products remain in
the search. No price may depend on the serialized order of zone rows.

A purchasable day pass or capped transferable single has one coverage
scope for its lifetime. When zone-priced, it needs explicit eligibility
zones, a row covering that entire set and a single applicable price
across that set. An unrestricted matcher cannot establish this scope.
For example, separate AB and BC rows at 320 each cannot cover a single
ABC transfer. Reject unsupported scopes before quoting.

For J-01 single-tap pricing, only a `validate` event creates a boarding.
An inspection, purchase, paired tap, correction, cycle boundary or price
epoch reference is outside this execution profile. Reject unsupported
input without producing a debit. The event type must match its detail.
After deduplicating retries, each source sequence must identify a single
event on the account. See [event identity](events.md#deduplication-and-quarantine)
and [independent reversals](ledger.md).

Every boarding must include the complete ordered, nonempty zone set when
zone prices or zone eligibility apply, and a mode when mode eligibility
applies. Missing data cannot establish coverage. M1 rejects quotes tied to
external prices, rider slots on boardings, distance observations and stop
counts because it cannot apply their pricing rules.

The event-only J-01 operation accepts one distinct imported entitlement with a
nonempty [half-open validity interval](events.md). Retries of the same event
are idempotent. Multiple distinct imports or a mix of imports and other events
are outside M1. See the [grant derivation](../conformance/CF-J01/DERIVATION.md).

## Byte format

Compiled IR is the byte prefix `FSIR`, zero, major version `1`, followed immediately by Fare
Solver canonical JSON for the normalized executable object. There is no length prefix or trailing
newline. The executable object has these fields:

- `ir_version`, `profile`, `policy_id`, `currency`, `timezone`, and `tzdb_version`;
- `price_schedules`, `products`, `windows`, `caps`, and `transfers`; and
- `resource_certificate`.

Rule arrays are ordered by ID. Set-valued ID arrays are sorted and deduplicated. Money is an
integer `amount_minor` plus explicit `currency`. References remain stable authored IDs. This
representation contains executable semantics only; embedded tests and authoring-only catalog
metadata do not enter IR.

`authored_policy_digest` is SHA-256 over the complete validated authored object in Fare Solver
canonical JSON. `compiled_ir_digest` is SHA-256 over the exact prefixed IR bytes. Both textual
digests use lowercase `sha256:` form.

## Resource certificate

The `real-time-m1` certificate is derived from the normalized policy and records:

- exact counts of price schedules, products, zone-price entries, windows, caps, transfers, and
  grant actions;
- `max_candidates_per_obligation = product_count`;
- `max_transfer_state_entries = sum(maximum_transfers + 1)` across transfer rules; and
- `max_ledger_entries_per_event = 1 + cap_count + grant_action_count`.

All certificate arithmetic is checked. The certificate is embedded in IR and therefore covered
by the compiled-IR digest.

The v1 ledger field counts a debit and cap effects. An uncapped pass can
also grant an entitlement on purchase. Hosts reserving fixed ledger space
must allow at least two entries per boarding for those policies. For example,
the first boarding in `CF-SYS-HSL/ab-day-with-abc-single` produces both
the AB day-pass debit and the corresponding grant.

## Overlapping J-03 windows

A free transfer is an option. It does not force the next boarding to consume the
first available ticket. A rule with zero permitted transfers gives the same
boarding prices as an absent rule, including under a spend cap. For uncapped
singles with competing products or zone prices,
consider the first validation of **each** potential ticket. Within each product and
zone row, one ticket covers that boarding and the next eligible validations, stopping
at the transfer limit or the exclusive time boundary. A shorter equal-price prefix
cannot improve coverage. Different products, lower zone rows and later starts can
improve the full-history optimum. Passes still cover their own service days.

For a single uniform ticket with an unrestricted free transfer, take the
longest eligible suffix ending at the last boarding, then repeat on the
remaining prefix. Time and count limits both permit every shorter suffix.
No ticket covering the last boarding can start earlier. Removing this suffix
therefore leaves the smallest possible prefix for the other purchases. By
induction this minimizes ticket count and gives the earliest start sequence
among tied plans. The same ticket ID, rule and priority occur at every start,
so the earlier action IDs break the tie. See
[`earliest-renewal`](../conformance/CF-J03/DERIVATION.md#earliest-renewal).

The FSIR product bound counts products per boarding. When expanding transfer states
into kernel candidates, a boarding can belong to at most `maximum_transfers + 1`
windows per product and applicable zone row. A covering start must be among that many
consecutive eligible boardings, including the boarding itself. The kernel bound for
this expansion is therefore the checked product of the certified product count,
transfer-state count and zone-row count (each factor at least one for flat prices or
no transfers). The FSIR fields and bytes remain unchanged. The kernel still checks
every candidate against its supplied bound before searching.

## Spend caps with single-ticket transfers

For one paid single and one day grant (C-05), select purchases in canonical
boarding order. A valid transfer is optional until the cap is reached. A paid
single, including a clipped one, opens a new J-03 window. The day grant can
cover additional zones within both its eligibility and the cap benefit scope.
It expires at the service-day boundary, while a paid window can cross that
boundary. Only validations eligible for the single count toward its transfer limit.

Two prefixes at the same boarding have identical continuations when service-day
spend, grant status and active single (anchor and remaining transfers) agree.
Keep the cheaper prefix, then the one with fewer purchases, then the earliest
purchase indices in canonical order. All purchases use the same product and
rule. This implements the solver objective without retaining equal continuations.
Every explored state consumes fuel. An exhausted budget issues no fare.

When every validation qualifies for the single, purchasing one whenever the
daily transfer window or count runs out gives an upper bound. Start a fresh
ticket each service day. Reaching the cap can only reduce charges and the
number of purchases in that day. Discard a prefix only if its cost and
purchase count already lose to this bound. A grant-only ride disables the
bound because the corresponding purchase sequence may be infeasible.
