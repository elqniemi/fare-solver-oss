# CF-SYS-HSL hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `ab-single`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: AB zone row = 320; no transfer or cap benefit applies.
2. Product/entitlement: AB_SINGLE covers zones A and B.
3. Ledger and settlement: One 320-unit debit and cap_progress=320; collect 320.
4. Period totals: HSL service-day cap total is 320.
5. Objective/adversarial check: Only the AB product matches.

## `ab-transfer`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 60 minutes is inside 90; 320 + 0 = 320.
2. Product/entitlement: AB_SINGLE and its transfer cover both boardings.
3. Ledger and settlement: One 320-unit debit and cap_progress=320; collect 320.
4. Period totals: HSL service-day cap total is 320.
5. Objective/adversarial check: Free reuse dominates a second 320 purchase.

## `adversarial-cap-grant`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 320 + 320 = 640; min(320,800-640)=160; fourth charge 0; total 800.
2. Product/entitlement: The clipped third AB_SINGLE grants DAY_COVERAGE for the fourth journey.
3. Ledger and settlement: Debits 320,320,160 plus cap_reached and grant; collect 800.
4. Period totals: HSL service-day cap total stays 800.
5. Objective/adversarial check: Transfer windows have expired between journeys, so only the cap changes price.
