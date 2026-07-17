# fare-solver

`fare-solver` is an exact, deterministic, auditable fare and cap solver. This repository contains
the public Rust engine, versioned contracts, conformance corpus, command-line interface, C and
WebAssembly boundaries, and Python bindings.

The project is under active development. The normative implementation sequence and acceptance
criteria are tracked in [`PLAN.md`](PLAN.md).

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
