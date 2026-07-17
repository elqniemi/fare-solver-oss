# Conformance vector format v1

**Status:** normative. A conforming Fare Solver implementation produces the same expected Decision
bytes for every applicable vector. Expected values are authored from the specification and the
arithmetic in `DERIVATION.md`; they are never copied from an engine run.

## Corpus layout

Each family owns a derivation and one or more cases:

```text
conformance/
  <family>/                         # CF-P01, CF-W01, CF-SYS-HSL, ...
    DERIVATION.md                   # hand derivation for every case in the family
    <case>/
      case.json                     # vector metadata
      policy.json                   # authored policy package
      events.json                   # ordered JSON array of canonical fare events
      compiled-ir.bin               # independently fixed IR input bytes for the case
      expected-decision.json        # hand-authored Decision object
```

Family and case directory names match `^CF-[A-Z0-9-]+$` and
`^[a-z0-9][a-z0-9-]*$`, respectively. A case directory contains exactly the five files above.
Symlinks and paths that escape the corpus root are rejected.

`case.json` has this closed shape:

```json
{
  "format_version": "1",
  "family": "CF-P01",
  "case": "flat-single",
  "taxonomy_ids": ["P-01"],
  "description": "One validation buys one flat fare.",
  "submission_order": ["evt_cf_p01_validate"],
  "evaluation_at": "2026-03-10T10:00:00Z",
  "expected_decision_digest": "sha256:..."
}
```

`taxonomy_ids` is nonempty, duplicate-free, and sorted by ASCII bytes. `evaluation_at` carries an
explicit UTC offset. The family and case fields must equal their directory names.
`submission_order` is optional. When absent, the events in `events.json` are submitted once in
their canonical order. When present, it lists event IDs in ingestion order and may repeat an ID to
represent a byte-identical idempotent submission. Every ID in `events.json` appears at least once,
and no other ID is allowed.

## Inputs and expected bytes

`policy.json` validates against `policy.schema.json`. Every item of `events.json` validates against
`fare-event.schema.json`, belongs to one account, and is stored in canonical event order from
`events.md`. Evaluation time and the exact `compiled-ir.bin` bytes complete the pure engine input;
future boundary fields are added through a new vector format version.

A runner resolves each `submission_order` ID to the exact canonical event object in `events.json`
and submits those bytes in the declared order. Validation, idempotent deduplication, and canonical
ordering produce the accepted `events.json` set before fare evaluation. This keeps accepted facts
unique while making duplicate and late-arrival replay behavior explicit and reproducible.

`expected-decision.json` validates against `decision.schema.json` and satisfies the semantic ledger
and explanation rules in `ledger.md`. Its expected bytes are the Fare Solver JCS bytes defined by
`canonical-json.md`, without a trailing newline. `expected_decision_digest` is SHA-256 over those
bytes. Pretty printing of the committed JSON file is not part of the expected output.

A runner compares its canonical Decision bytes directly with these expected bytes before reporting
success. Comparing parsed values, totals alone, or hashes alone is insufficient: the hash is an
integrity aid, while byte equality is correctness. Native, Wasm, Python, and wazero runners all use
the same corpus and comparison rule.

## Hand derivation

Every family has one `DERIVATION.md` written without using engine output. For each case it names the
applicable taxonomy IDs, orders the input events, shows all monetary arithmetic in integer minor
units, identifies the chosen product or entitlement, lists the ledger delta and period totals, and
explains the objective tie-break when alternatives exist. A reviewer must be able to reconstruct
every expected Decision field from the derivation and source contracts.

If an expected byte changes, the derivation and review justification change in the same commit.
Tools may validate, canonicalize, and hash a hand-authored expected object, but may not generate or
rewrite the expected object from the engine under test.

## Loader and failure rules

A loader processes family and case directories in ascending byte order and rejects:

- missing, extra, unreadable, or malformed files;
- absent or empty family derivations;
- directory/manifest identity mismatches or duplicate taxonomy IDs;
- a submission order that omits an accepted event or names an unknown event;
- schema-invalid policies, events, or Decisions;
- event account mismatches or noncanonical event order;
- a Decision policy/IR digest that does not match the case inputs;
- an expected-decision digest mismatch;
- malformed explanation graphs, missing evidence, or other ledger semantic violations.

Unknown `format_version` values fail loudly. A loader never skips a malformed case, fills a missing
field, invokes the engine to repair expected output, or accepts a partial corpus.

The initial parse-only Rust loader lives in `crates/conformance`; the independent specification
validator also enforces schemas, digests, and cross-file invariants in CI.
