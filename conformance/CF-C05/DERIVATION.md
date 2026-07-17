# CF-C05 hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `below-grant-threshold`

Taxonomy: C-05, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 300 + 300 = 600, which is 200 below the 800 threshold.
2. Product/entitlement: Both obligations buy SINGLE; no pass exists yet.
3. Ledger and settlement: Two debits and cap_progress=600; settlement collects 600.
4. Period totals: Daily cap total is 600.
5. Objective/adversarial check: Grant is unavailable below threshold.

## `grant-at-threshold`

Taxonomy: C-05, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 300 + 300 = 600; min(300,800-600)=200; total 800.
2. Product/entitlement: The clipped third SINGLE reaches the threshold and grants DAY_COVERAGE.
3. Ledger and settlement: Debits are 300,300,200 followed by cap_reached and entitlement_grant; collect 800.
4. Period totals: Daily cap total is exactly 800.
5. Objective/adversarial check: Clipping precedes the grant; no 100-unit overcharge occurs.

## `adversarial-post-grant`

Taxonomy: C-05, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 300 + 300 + 200 + 0 = 800.
2. Product/entitlement: DAY_COVERAGE granted on event three covers event four.
3. Ledger and settlement: Three debits, cap_reached, and entitlement_grant; collect 800.
4. Period totals: Daily cap total remains 800 after the covered boarding.
5. Objective/adversarial check: Post-grant accrual is disabled explicitly.
