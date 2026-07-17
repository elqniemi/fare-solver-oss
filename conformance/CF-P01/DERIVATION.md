# CF-P01 hand derivations

Expected values in this family are derived from P-01 and the v1 Decision/ledger contracts. No
engine output is used.

## `flat-single`

1. The sole event is `evt_cf_p01_validate`, a single-tap validation at `08:00:00Z`. With one
   event, canonical event ordering is unchanged.
2. Product `SINGLE` covers one boarding. Its P-01 base price is exactly `300` EUR minor units.
   There are no service, dynamic, rider/media/group, or promotion modifiers, so
   `300 + 0 = 300` minor units.
3. The only legal plan step purchases `SINGLE` for `obligation_cf_p01_1`. No alternative product
   exists, so no objective tie-break is needed.
4. The ledger delta is one `debit` for `300 EUR`, supported by `rule_flat_300` and the validation
   event. The passenger settlement instruction is `collect 300 EUR`; no entitlement or period
   accumulator is created.
5. The explanation root links that one ledger entry to the same rule and event. Policy, IR, and
   expected Decision digests are computed from the exact case files under `canonical-json.md`.

## `flat-two-boardings`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: each independent boarding costs `300`; `300 + 300 = 600` EUR minor units.
2. Product: `SINGLE` is the only eligible product for each obligation.
3. Ledger and settlement: two `300` debits produce a `collect 600 EUR` instruction.
4. Period totals: no accumulator is created.
5. Objective check: each obligation has one legal covering plan, so no tie exists.

## `adversarial-zero-price`

Taxonomy: P-01. Canonical event order is the order in `events.json`.

1. Arithmetic: the declared flat price is exactly `0`; `0 + 0 = 0` EUR minor units.
2. Product: `FREE_SINGLE` covers the boarding without inferring a missing fare.
3. Ledger and settlement: one zero-unit debit records coverage and settlement action is `none`.
4. Period totals: no accumulator is created.
5. Adversarial check: zero is the valid lower price boundary, not an absent-price fallback.
