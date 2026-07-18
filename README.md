# fare-solver

`fare-solver` is an exact, deterministic, auditable fare and cap solver. This repository contains
the public Rust engine, versioned contracts, conformance corpus, command-line interface, C and
WebAssembly boundaries, and Python bindings.

The project is under active development. The normative implementation sequence and acceptance
criteria are tracked in [`PLAN.md`](PLAN.md).

## Python quickstart

Install the wheel, load an authored policy, and obtain an exact typed decision:

```python
import fare_solver as fs

policy = fs.Policy.from_json_path("policy.json")
events = [fs.Event.tap_in(at="2026-03-10T10:00:00Z", zones=["A"])]
decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")
```

See the [Python guide](docs/PYTHON-API.md), generated [API reference](docs/PYTHON-REFERENCE.md),
and executable [cap-exploration notebook](examples/python-quickstart.ipynb).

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
