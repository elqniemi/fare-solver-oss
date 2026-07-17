# CF-J01 hand derivations

Expected values in this family are derived from J-01 and the v1 Decision/ledger contracts. No
engine output is used.

## `imported-entitlement`

1. The sole event is `evt_cf_j01_entitlement`, so canonical event ordering is unchanged. Its
   explicit half-open interval is `[2026-03-01T00:00:00+01:00,
   2026-04-01T00:00:00+02:00)` and contains the event instant.
2. J-01 imports `MONTH_PASS` as an externally established entitlement. The solver does not infer a
   purchase and does not charge its nominal policy price. Passenger arithmetic is therefore
   `0 EUR debit - 0 EUR credit = 0 EUR`.
3. The ledger delta contains one `entitlement_grant` naming `MONTH_PASS`; the post-decision
   entitlement has exactly the event-supplied half-open validity. Settlement is `none 0 EUR` and
   there are no fare obligations or plan steps.
4. The explanation root links the grant to `rule_import_entitlement` and the imported-entitlement
   event. Policy, IR, and expected Decision digests are computed from the exact case files under
   `canonical-json.md`.

