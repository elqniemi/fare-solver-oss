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

