# CLAUDE.md — fare-solver-oss

Read `AGENTS.md` first — project map, build/test commands, invariants, git discipline. This file
adds Claude-specific working rules.

- **Spec-first, always:** taxonomy ID (`docs/FARE-TAXONOMY.md`) → `spec/` change →
  hand-derived `conformance/` vector with `DERIVATION.md` → engine → Python bindings. Do not
  write solver code for semantics that lack a vector.
- **Never weaken an invariant to make a test pass** — no floats near money, no clock/RNG/IO in
  engine crates, kernel never imports transit crates, byte-identical native/Wasm/Python. If an
  invariant seems to block you, stop and surface it instead of working around it.
- **Never regenerate expected conformance bytes from the engine.** If output bytes changed, show
  the diff and re-derive the arithmetic by hand in the PR.
- **Python API changes start in `docs/PYTHON-API.md`** (normative), then stubs, then
  implementation — same PR. Doc examples are doctests; keep them runnable.
- After touching `money`, `windows`, `caps`, or `solver`, run the relevant families via
  `cargo run -p cli -- conformance run conformance/` before declaring done, and say which
  families you ran.
- **Git:** commit at every green step; conventional message + task ID (`feat(windows): … 
  [ENG-04]`); one logical change per commit; amend/reword if the message drifts from reality.
  Worktrees only when several agents must work this repo simultaneously — delete them right
  after the branch is pushed.
- **Parallel agents:** pick PLAN tasks with no dependency edge between them (they own disjoint
  crates); coordinate only on `spec/` and shared IR reviews.
- **No retrospective meta-commentary.** When an instruction or decision is revised, silently
  follow the latest version: produce the artifact as if the current instruction had been active
  from the outset. Do not mention the earlier request, contrast with it, describe what changed,
  or use phrases like "instead", "previously", or "updated version" — in documents or in
  replies. History belongs in git, not in deliverables.
