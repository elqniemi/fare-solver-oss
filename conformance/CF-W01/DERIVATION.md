# CF-W01 hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `before-service-anchor`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 04:29 is one minute before the 04:30 anchor; charge = 300.
2. Product/entitlement: SINGLE covers the boarding.
3. Ledger and settlement: One 300-unit debit; settlement collects 300.
4. Period totals: The 2026-06-09 service-day total becomes 300.
5. Objective/adversarial check: The half-open boundary assigns this instant to the prior period.

## `at-service-anchor`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 04:30 equals the inclusive service-day start; charge = 300.
2. Product/entitlement: SINGLE covers the boarding.
3. Ledger and settlement: One 300-unit debit; settlement collects 300.
4. Period totals: The 2026-06-10 service-day total becomes 300.
5. Objective/adversarial check: Exact anchor equality selects the new period.

## `adversarial-anchor-straddle`

Taxonomy: W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 300 before the anchor + 300 after the anchor = 600 settlement.
2. Product/entitlement: Each boarding buys SINGLE.
3. Ledger and settlement: Two 300-unit debits; settlement collects 600.
4. Period totals: Independent service-day totals are 300 for June 9 and 300 for June 10; the Decision summary records 600 across the evaluated split.
5. Objective/adversarial check: No amount is clipped across the boundary.
