# fare-solver testbed

A local, zero-dependency GUI for exercising the `fare` CLI: edit a policy and
an event stream, run `solve` / `explain` / `policy digest`, load any
conformance case as a preset, and compare solve output against the case's
expected decision. It contains no fare logic — every result comes from the CLI
binary.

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

## Usage notes

- Pick a case from the CASE dropdown and press LOAD to fill the editors and
  the `--at` field; pressing SOLVE then shows MATCH/MISMATCH against the
  case's `expected-decision.json` (with a line diff on mismatch).
- Ctrl+Enter (Cmd+Enter) runs SOLVE.
- CONFORMANCE runs `fare conformance run` over the whole corpus.
- Editors accept JSON policies; `--format yaml` is not exposed.
