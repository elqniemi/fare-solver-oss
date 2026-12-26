# CF-J03 hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `free-transfer-within-window`

Taxonomy: J-03. Canonical event order is the order in `events.json`.

1. Arithmetic: 89 minutes = 5,340 seconds, which is less than 5,400; 300 + 0 = 300.
2. Product/entitlement: The first SINGLE supplies the transfer entitlement.
3. Ledger and settlement: One 300-unit debit; settlement collects 300.
4. Period totals: No cap period is created.
5. Objective/adversarial check: Reuse is strictly cheaper than a second purchase.

## `transfer-expired`

Taxonomy: J-03. Canonical event order is the order in `events.json`.

1. Arithmetic: 91 minutes = 5,460 seconds, beyond 5,400; 300 + 300 = 600.
2. Product/entitlement: Each boarding needs its own SINGLE.
3. Ledger and settlement: Two 300-unit debits; settlement collects 600.
4. Period totals: No cap period is created.
5. Objective/adversarial check: Expired reuse is not a legal alternative.

## `adversarial-half-open-boundary`

Taxonomy: J-03. Canonical event order is the order in `events.json`.

1. Arithmetic: 90 minutes = 5,400 seconds; [start,end) excludes the endpoint, so 300 + 300 = 600.
2. Product/entitlement: The expired entitlement cannot cover the second boarding.
3. Ledger and settlement: Two 300-unit debits; settlement collects 600.
4. Period totals: No cap period is created.
5. Objective/adversarial check: Endpoint equality resolves to expiry, never grace.

## `subsecond-expiry`

Under the same J-03 policy as `free-transfer-within-window`, the interval from
08:00:00.900Z to 09:30:00.100Z lasts 5,399 seconds plus 200 milliseconds. The second
validation precedes the exclusive expiry by 800 milliseconds. The first SINGLE covers
both rides, so the sole debit and settlement are 300 EUR minor units. No cap applies.
Ignoring fractions on both timestamps would incorrectly charge a second 300.

## `earliest-renewal`

J-03 uses the same SINGLE as `free-transfer-within-window`. The 06:00 and
08:00 validations are two hours apart, beyond the 90-minute window. At
least two tickets are necessary. Buying at 06:00 and 07:00 covers all three
rides for 300 + 300 = 600 EUR minor units, as does buying at 06:00 and
08:00. Both plans tie on total, charge count, priorities, product IDs and
rule IDs. The 07:00 purchase has the earlier action ID. The 08:00 boarding
reuses that ticket. The two debits therefore belong to the first two
validations. There are no grants or cap periods.
