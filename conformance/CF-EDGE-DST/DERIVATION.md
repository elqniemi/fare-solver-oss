# CF-EDGE-DST hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `spring-forward-23h`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Boundary instants are 2026-03-28 04:30+02 and 2026-03-29 04:30+03: 23 elapsed hours; charge 300.
2. Product/entitlement: SINGLE covers the validation.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: The spring-forward service-day total is 300.
5. Objective/adversarial check: No normalization to 24 hours is allowed.

## `fall-back-25h`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Boundary instants are 2026-10-24 04:30+03 and 2026-10-25 04:30+02: 25 elapsed hours; charge 300.
2. Product/entitlement: SINGLE covers the validation.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: The fall-back service-day total is 300.
5. Objective/adversarial check: No normalization to 24 hours is allowed.

## `adversarial-repeated-hour`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 03:30+03 precedes 03:30+02 by one real hour; 300 + 300 = 600.
2. Product/entitlement: Each explicit instant buys SINGLE.
3. Ledger and settlement: Two causally ordered 300-unit debits; collect 600.
4. Period totals: Both occur before the 04:30 anchor and total 600 in the same service day.
5. Objective/adversarial check: Offsets disambiguate the repeated wall time exactly.
