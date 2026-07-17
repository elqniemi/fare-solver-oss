# Contributing

Read [`AGENTS.md`](AGENTS.md), [`PLAN.md`](PLAN.md), and
[`docs/CODE-GUIDELINES.md`](docs/CODE-GUIDELINES.md) before making changes.

## Workflow

1. Select an unblocked task from `PLAN.md` and use a short-lived branch.
2. Follow the spec-first sequence: taxonomy, schema, hand-derived vector, implementation,
   bindings.
3. Commit each green, coherent step with a conventional commit that includes the task ID.
4. Open a pull request containing the task's completed Definition of Done checklist and links to
   successful CI runs.

Protected branches require all CI checks, an up-to-date branch, and at least one approving review.
Money and window changes require two approving reviews; at least one reviewer must record that the
relevant `CF-*` families passed locally. Force pushes and direct commits to protected branches are
disabled. Generated protobuf code is reviewed but never edited by hand.

## Required local checks

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo deny check
buf lint
./scripts/check-kernel-deps.sh
```

Python changes additionally require a clean `maturin build`, `pytest`, and `mypy --strict .` from
`bindings/python`.

