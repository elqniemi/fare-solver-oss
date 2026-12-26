# fare-solver

`fare-solver` is an exact, deterministic, auditable fare and cap solver. This repository contains
the public Rust engine, versioned contracts, conformance corpus, command-line interface, C and
WebAssembly boundaries, and Python bindings.

The project is under active development. The normative implementation sequence and acceptance
criteria are tracked in [`PLAN.md`](PLAN.md).

## Python quickstart

Install the wheel and run this example from the repository root.

```python
import fare_solver as fs

policy = fs.Policy.from_json_path("conformance/CF-P01/flat-single/policy.json")
events = [fs.Event.validate(at="2026-03-10T10:00:00Z", mode="bus", source_sequence=1)]
decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")
assert decision.total == fs.Money(300, "EUR")
```

See the [Python guide](docs/PYTHON-API.md), generated [API reference](docs/PYTHON-REFERENCE.md),
and executable [cap-exploration notebook](examples/python-quickstart.ipynb).

## Transit quotes and offline operation

- Convert a planned [NetWeevil or HSL Digitransit itinerary](tools/transit/README.md)
  to validation events using authoritative zone data. Pipe them into `fare solve`
  or pass them to Python.
- Serve [stateless boarding requests](spec/edge.md) with a prepared policy. The
  [worker and device guide](tools/edge/README.md) shows signed activation, local
  provisional quotes, encrypted replay and a two-replica peak test.
- See [measured performance and limits](docs/perf/boarding.md) and the
  [decision byte-equality gate](docs/CONFORMANCE-GATE.md).

These examples use illustrative M1 policies. A planned trip is hypothetical, and
an offline quote can be revised when other devices reconnect. Account settlement
and ticket issuance belong to the integrating system.

## Development

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
./scripts/check-kernel-deps.sh
./scripts/check-crate-contracts.sh
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for review and contribution requirements.
