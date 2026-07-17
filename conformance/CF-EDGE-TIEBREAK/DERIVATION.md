# CF-EDGE-TIEBREAK hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `equal-cost-product-id`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Both candidates cost 300; minimum total is 300.
2. Product/entitlement: A_SINGLE is selected because A_SINGLE sorts before B_SINGLE.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Canonical product ID is the first differing objective component.

## `equal-cost-fewer-steps`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: One 600-unit two-ride product ties two 300-unit singles: 600 = 300 + 300.
2. Product/entitlement: A_TWO_RIDE wins because one purchase step is fewer than two.
3. Ledger and settlement: One 600-unit debit; collect 600.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Step count resolves the equal monetary objective before product ID.

## `adversarial-rule-id`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Both rule paths produce the same SINGLE at 300.
2. Product/entitlement: The plan uses rule_a because its ID sorts before rule_b.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: The final canonical rule-ID tie-break is stable under iteration shuffling.
