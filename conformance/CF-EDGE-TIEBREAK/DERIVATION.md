# CF-EDGE-TIEBREAK hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `equal-cost-product-id`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Both candidates cost 300; minimum total is 300.
2. Product/entitlement: Both candidates have priority 10; A_SINGLE is selected because its ID sorts
   before B_SINGLE.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Canonical product ID is the first differing objective component.

## `equal-cost-fewer-steps`

Taxonomy: P-01, P-17, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: One 600-unit service-day pass ties two 300-unit singles: 600 = 300 + 300.
2. Product/entitlement: A_PASS is valid from its 08:00Z purchase through the exclusive 03:30Z
   service-day boundary and covers both obligations. It wins because it creates one charge-producing
   action rather than two.
3. Ledger and settlement: One 600-unit debit and the corresponding pass grant; collect 600.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Charge-producing action count resolves the equal monetary objective
   before product priority or ID.

## `adversarial-product-priority`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: A_SINGLE and B_SINGLE each cost 300.
2. Product/entitlement: A_SINGLE wins because priority 10 precedes priority 20.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Declared product priority resolves the equal monetary plans before
   canonical product ID.
