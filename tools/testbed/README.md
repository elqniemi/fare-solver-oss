# fare-solver testbed

A local, zero-dependency GUI for exercising the `fare` CLI: edit a policy (the
operator's fare rules) and an event stream (a rider's journey), run `solve` /
`explain` / `policy digest`, load any conformance case as a preset, and compare
solve output against the case's expected decision. It contains no fare logic —
every result comes from the CLI binary.

## Run

```sh
cargo build -p fare-solver-cli          # once, to produce target/debug/fare
node tools/testbed/server.mjs           # then open http://127.0.0.1:4321
```

Requires Node 18+. The server binds to loopback only.

## Configuration

| Variable   | Default              | Meaning                       |
|------------|----------------------|-------------------------------|
| `PORT`     | `4321`               | HTTP port                     |
| `FARE_BIN` | `target/debug/fare`  | Path to the CLI binary to use |

## The screen

- **1 · CASE** — saved scenarios from `conformance/`; each pairs a policy and a
  journey with the decision the engine is expected to produce. LOAD fills both
  editors and the AT field.
- **POLICY.JSON** — the operator's fare rules: prices, products, caps, windows,
  transfer rules.
- **EVENTS.JSON** — the rider's journey: the taps and validations recorded for
  one fare account.
- **2 · AT** — evaluate the fare as of this moment (RFC 3339, with offset).
- **3 · SOLVE** the fare decision, **EXPLAIN** the decision plus its
  step-by-step reasoning, **DIGEST** the fingerprint of the policy,
  **CONFORMANCE** a re-run of every saved scenario.
- **OUTPUT** — a plain-language SUMMARY, then the RAW JSON the engine printed.
  Every button carries the same explanation as a hover tooltip.

## Usage notes

- The summary is derived in `app.js` from the decision JSON: charges and their
  products, totals per currency (formatted from integer minor units, never
  floats), cap progress, entitlement grants, the settlement instruction, and
  coverage/finality in words. If the output cannot be parsed, or a field is
  missing, that part of the summary is dropped and the raw JSON stands alone.
- After LOAD, SOLVE reports MATCH or MISMATCH against the case's
  `expected-decision.json` (key order ignored). On mismatch the raw pane lists
  the differing lines: `-` lines are the expected decision, `+` lines are what
  this run produced.
- Ctrl+Enter (Cmd+Enter) runs SOLVE.
- CONFORMANCE runs `fare conformance run` over the whole corpus and reports how
  many scenarios reproduced their recorded decision.
- Editors accept JSON policies; `--format yaml` is not exposed.
