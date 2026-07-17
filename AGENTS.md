# AGENTS.md — fare-solver-oss

Instructions for AI coding agents (and new humans). Read before touching anything.

## What this repo is

The open-source (Apache-2.0) half of the fare-solver project: an exact, deterministic, auditable
fare/cap solver.

- `crates/` — Rust workspace: domain-neutral kernel (`money`, `timebase`, `windows`, `caps`,
  `policy-core`, `solver`, `explanation`) + transit vertical (`transit-model`, `transit-policy`,
  `transit-journey`) + `engine`, `ffi` (only unsafe-allowed crate), `wasm`, `cli`, `conformance`.
- `spec/` — protobuf, JSON Schemas, OpenAPI, FFI + canonical-JSON contracts. The contract with
  the cloud repo and all embedders.
- `conformance/` — golden vectors (`CF-*` families). **Byte-equality across Rust native, Wasm,
  and the Python bindings is the definition of correct.**
- `bindings/python` — PyO3/maturin package `fare-solver` (import `fare_solver`). API is normative
  in `docs/PYTHON-API.md`; the bindings contain zero fare logic.
- `docs/` — `FARE-TAXONOMY.md` (normative P/W/C/J/G-* coverage IDs), `PYTHON-API.md`,
  `CODE-GUIDELINES.md`.
- `PLAN.md` — the task list for this repo. System-wide design: `../docs/ARCHITECTURE.md`
  (workspace root). Cloud service work does NOT belong here — see `../fare-solver-cloud`.

## How to pick up work

1. Find the task in `PLAN.md`; check `Deps` are complete. Tasks without a dependency edge own
   disjoint crates/dirs and are safe in parallel.
2. **Spec-first order:** taxonomy ID → `spec/` schema → hand-derived `conformance/` vector (with
   `DERIVATION.md`) → engine → bindings. Never implement fare semantics without a vector.
3. Done = every DoD checkbox holds **in CI**; paste the ticked checklist into the PR description.

## Build & test

```
cargo build --workspace && cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check && cargo deny check
cargo run -p cli -- conformance run conformance/
# Python bindings
cd bindings/python && maturin develop && pytest && mypy --strict .
```

## Non-negotiable invariants (violating any is a blocking review failure)

1. **No floats near money, distance-pricing, or cap accumulation.** Integer minor units +
   explicit currency, checked arithmetic.
2. **Engine purity:** no network, filesystem, wall clock, RNG, or env access in library crates.
   Evaluation time is an explicit input. tzdb is embedded versioned data, never the OS database.
3. **Determinism:** ordered collections wherever iteration order can reach output. Same inputs →
   byte-identical decision, forever.
4. **Exactness, never approximation:** unsupported or over-budget policies fail loudly at
   compile/activation. No silent fallbacks or heuristics.
5. **`#![forbid(unsafe_code)]`** except `crates/ffi` (+ PyO3 boundary), with documented
   `// SAFETY:` blocks inventoried in `UNSAFE.md`.
6. **Kernel direction (G-01):** kernel crates never import `transit-*`, `ffi`, `wasm`, `cli`, or
   `bindings/*`.
7. **Conformance vectors are authored by hand from the spec** — never regenerate expected bytes
   from the engine under test. If your change alters output bytes, show the vector diff and
   re-derive the arithmetic in the PR.
8. **Python bindings mirror the engine exactly:** no fare logic in Python; API changes start in
   `docs/PYTHON-API.md`; naive datetimes and float money are typed errors.

## Git discipline

- **Keep commit history current and truthful.** Commit at every green, coherent step — never let
  hours of work pile up uncommitted. Conventional commits with the PLAN task ID
  (`feat(solver): … [ENG-07]`); the message must describe what the commit actually contains —
  reword/amend before pushing if the work drifted from the message.
- **Right-sized commits:** one logical change per commit; each commit builds and passes the tests
  it touches; split refactors from behavior changes. If the message needs "and", split it.
- **Work on branches in the main checkout by default. Use `git worktree` only when absolutely
  necessary** — e.g., several agents working this repo in parallel at the same time — and remove
  the worktree as soon as its branch is pushed. Never leave stale worktrees.
- Money and window code needs two reviewers; one must run the relevant `CF-*` families locally
  and say so in the review.

## No retrospective meta-commentary

Later instructions and decisions supersede earlier ones silently. Write every deliverable —
docs, code, comments, commit messages, responses — as if the current state had been the intent
from the outset. Never narrate what changed, reference superseded versions or plans, or contrast
with earlier states ("instead of", "previously", "updated version", "as requested", "changed
from"). Change tracking lives in git history and PR descriptions, not inside the artifact. Where
prior context is materially necessary (a migration guide, a changelog entry), make it an
explicit, separate artifact.

## Common traps

- Don't use `chrono`/OS time — use `timebase`. Don't put calendar math anywhere but
  `timebase`/`windows`.
- Rolling windows can't clip accumulators like calendar windows (amounts age out) — read
  `docs/FARE-TAXONOMY.md` §2 before touching `windows`/`caps`.
- No defaults for money-relevant policy fields (accrual basis, scope, clamping, straddle) — the
  schema requires explicitness.
- Generated code (buf) is committed but never hand-edited.
- `panic!`/`unwrap` in library crates: only for statically provable invariants, comment required.
