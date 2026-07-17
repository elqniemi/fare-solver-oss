# Code Guidelines — fare-solver-oss (Rust + Python bindings + spec)

## Shared rules

1. **Money is integer minor units with an explicit currency.** No floats in any code path that
   can touch money, distance-to-price conversion, or cap accumulation. Currency mixing without an
   explicit declared conversion is a validation error, never a cast.
2. **Time is an instant with a mandatory UTC offset.** Offset-less timestamps are parse errors.
   All calendar/window math goes through `timebase`/`windows`. The OS timezone database is never
   used; tzdb is versioned embedded data selected by the policy.
3. **Determinism:** no wall clock, RNG, environment, network, or filesystem inside engine library
   crates. Evaluation time is an explicit parameter. Iteration order that can affect output comes
   from ordered structures (BTreeMap/sorted slices), never hash maps.
4. **Spec-first:** behavior changes start in `spec/` and `conformance/`. Generated code (buf) is
   never hand-edited.
5. **Errors are typed and machine-readable** with stable codes enumerated in `spec/ffi.md`.
6. **No secrets, PANs, or realistic personal data in fixtures or tests** — obvious fakes only
   (`acct_test_…`).
7. **Taxonomy IDs (P/W/C/J/G-*) appear in module docs and conformance family names** so coverage
   stays greppable.
8. **Comments** state constraints and invariants the code can't express, not narration.

## Rust

- **Toolchain:** pinned via `rust-toolchain.toml`; MSRV declared and CI-tested; MSRV bumps are
  their own PR.
- **Safety:** `#![forbid(unsafe_code)]` everywhere except `crates/ffi` and the PyO3 boundary in
  `bindings/python`; every `unsafe` block has a `// SAFETY:` comment and is inventoried in the
  crate's `UNSAFE.md`.
- **Lints:** workspace `[lints]`: clippy all + pedantic, `-D warnings` in CI, short documented
  allowlist. Additionally deny: `clippy::float_arithmetic` in `money`, `windows`, `caps`,
  `solver`; `clippy::unwrap_used`/`expect_used` in library crates (allowed in tests and `cli`);
  `clippy::indexing_slicing` in `solver`.
- **Panics:** library crates must not panic on any input — `Result` with `thiserror` types.
  `unwrap/expect` only for statically provable invariants, with the invariant named in a comment.
  FFI/Wasm/Python boundaries convert panics to error codes; fuzzing enforces panic-freedom.
- **Dependencies:** minimal, reviewed; `cargo-deny` gates licenses/duplicates/advisories. No
  `chrono` (tzdb determinism — use `timebase`); no `anyhow` in library crates (fine in `cli`);
  no `build.rs` network access.
- **Kernel direction (G-01):** `money`, `timebase`, `windows`, `caps`, `policy-core`, `solver`,
  `explanation` never depend on `transit-*`, `ffi`, `wasm`, `cli`, or `bindings/*`. CI-enforced.
- **Testing:** `proptest` for invariants (exactness oracle, replay invariance, rounding); golden
  vectors live in `/conformance`, never inside crate test files; `cargo-fuzz` targets for every
  parser and the solver entry; coverage thresholds only where the plan requires (money rounding
  100%).
- **Docs:** `#![deny(missing_docs)]` on public kernel crates; each `lib.rs` states its purity
  contract and taxonomy IDs.
- **Formatting:** default `rustfmt`, CI-checked. No style debates.

## Python bindings (`bindings/python`)

- **The bindings contain no fare logic.** They marshal to/from the `engine` crate; any behavior
  difference from the CLI on a conformance vector is a release-blocking bug.
- **API shape is normative in `docs/PYTHON-API.md`** — change the doc first, then the code, in
  the same PR.
- **Types:** every public symbol appears in the `.pyi` stubs; `py.typed` shipped;
  `mypy --strict` on stubs and doc examples in CI. Returned objects are frozen and picklable.
- **No floats for money, no naive datetimes** — constructors raise typed errors immediately, with
  messages that say what to pass instead.
- **Exceptions** mirror the FFI error taxonomy 1:1; every exception carries `.code` and
  `.to_dict()`; `PolicyError.issues[*].json_pointer` must point into the authored document.
- **GIL:** `solve()`/`simulate()` release the GIL during engine execution; no Python callbacks
  into the engine.
- **Docs are tests:** every example in `PYTHON-API.md` and the README quickstart runs as a
  doctest/notebook job in CI.
- **Packaging:** maturin, abi3 ≥ 3.10, wheel matrix per PLAN PY-01, zero runtime deps; versions
  in lockstep with the engine.

## Spec, schema, and conformance authoring

- JSON Schemas: draft 2020-12; `additionalProperties: false` on money-relevant objects; explicit
  `required` for any field whose absence could change a charge (no monetary defaults).
- Conformance expected values are **hand-derived**, with the arithmetic written out in the
  family's `DERIVATION.md` — never generated from the engine under test.
- Every schema change ships with: coverage-table update (`spec/policy-coverage.md`), ≥ 1 positive
  and ≥ 1 negative fixture, and a `buf breaking` / JSON-Schema compatibility note.

## Git and review discipline

- **Commit continuously and accurately.** Commit at every green, coherent step — don't let hours
  of work sit uncommitted. Messages are conventional commits (`feat(solver): … [ENG-07]`,
  `spec: … [SPEC-02]`, `conf:`, `fix(windows):`) with the PLAN task ID; the message describes
  what the commit actually contains (update it if the work changed — history must stay truthful).
- **Commit sizing:** one logical change per commit; each commit builds and passes the tests it
  touches. Split refactors from behavior changes. A spec change, its vectors, and the
  implementation may be separate commits in one PR — each self-consistent. If a commit message
  needs "and", it's probably two commits.
- **Branches, not worktrees, by default.** Use `git worktree` only when genuinely necessary —
  e.g., multiple agents working the same repo in parallel — and remove the worktree as soon as
  the branch is pushed. Never leave stale worktrees behind.
- A PR that changes solver output includes the conformance-vector diff and the hand-derived
  justification. Money and window code needs two reviewers, one of whom ran the relevant `CF-*`
  families locally and says so.
- CI is the arbiter: if a rule here isn't CI-enforced yet, add the enforcement with (or before)
  the first PR it would have caught.
