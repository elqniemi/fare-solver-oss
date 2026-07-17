# CF-P02 hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `ab-two-zone`

Taxonomy: P-02. Canonical event order is the order in `events.json`.

1. Arithmetic: The touched set is {A,B}; the table gives 320 EUR minor units.
2. Product/entitlement: AB_SINGLE is eligible for exactly A and B.
3. Ledger and settlement: One 320-unit debit; settlement collects 320.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Only one zone row matches.

## `abc-three-zone`

Taxonomy: P-02. Canonical event order is the order in `events.json`.

1. Arithmetic: The touched set is {A,B,C}; the table gives 440 EUR minor units.
2. Product/entitlement: ABC_SINGLE covers all three zones.
3. Ledger and settlement: One 440-unit debit; settlement collects 440.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: The narrower AB product is ineligible because C is touched.

## `adversarial-highest-zone`

Taxonomy: P-02. Canonical event order is the order in `events.json`.

1. Arithmetic: The touched set includes C, so the declared ABC row is 440; AB 320 is not applicable.
2. Product/entitlement: ABC_SINGLE is the least covering product.
3. Ledger and settlement: One 440-unit debit; settlement collects 440.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Canonical zone order A,C does not change highest-zone selection.
