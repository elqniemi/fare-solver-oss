# CF-EDGE-REPLAY hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `late-event-canonical-order`

Taxonomy: J-01, J-02. `submission_order` ingests the 09:00 event before the late 08:00 event;
the accepted canonical order is the order in `events.json`.

1. Arithmetic: Submission order is 09:00 then 08:00; canonical time order is 08:00 then 09:00;
   300 + 300 = 600.
2. Product/entitlement: Each reconstructed boarding buys SINGLE.
3. Ledger and settlement: Two ordered 300-unit debits; collect 600.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Replay order is determined by event keys, not ingestion order.

## `identical-duplicate-dedup`

Taxonomy: J-01. `submission_order` names the exact event bytes twice; the accepted canonical set
is the single event in `events.json`.

1. Arithmetic: Two submitted copies have one event ID and identical bytes, so the accepted set contains one event; total 300.
2. Product/entitlement: One SINGLE covers the accepted validation.
3. Ledger and settlement: One 300-unit debit; collect 300.
4. Period totals: No accumulator is created.
5. Objective/adversarial check: Deduplication precedes ordering and cannot double-charge.

## `adversarial-reversal`

Taxonomy: C-08, J-01. Canonical event order is the order in `events.json`.

1. Arithmetic: Original debit 300 minus reversal credit 300 = 0.
2. Product/entitlement: The reversal removes the SINGLE obligation from the replayed result.
3. Ledger and settlement: A 300 debit followed causally by a 300 credit; settlement is none.
4. Period totals: Any provisional accumulator returns to zero.
5. Objective/adversarial check: The append-only credit preserves the original ledger fact.
