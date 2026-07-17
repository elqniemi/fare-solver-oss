# fare-solver-oss — Implementation Plan

**Scope of this repo:** Rust engine (kernel + transit vertical), `spec/`, `conformance/`, CLI,
C-ABI/Wasm builds, **Python bindings**, Fare Agent Interop Profile (FAIP), local MCP adapter,
other adapters, edge runtime. Apache-2.0, public.
Cloud tasks live in `fare-solver-cloud/PLAN.md`; the workspace-level index and cross-repo
integration gates live in the root `PLAN.md`.

Read `../docs/ARCHITECTURE.md` (system design, decision log), `docs/FARE-TAXONOMY.md`
(normative P/W/C/J/G-* coverage IDs), `docs/PYTHON-API.md` (normative bindings API),
`docs/CODE-GUIDELINES.md`.

**How to read tasks:** `Deps` must be complete first; tasks with no dependency edge between them
are parallel-safe (disjoint crates/dirs). `DoD` items must hold **in CI**. Milestones M0–M4 are
shared with the cloud repo; cross-repo exit criteria are in the root index.

---

## M0 — Foundations

Exit: repo builds green in CI; fare v1 and FAIP v1 contracts in `spec/` merged; `money`,
`timebase`, `windows` crates complete with property tests.

### REPO-01 — Repo bootstrap
- Deps: —
- Do: cargo workspace per ARCHITECTURE §3.5 (incl. `bindings/python`, `spec/`, `conformance/`
  dirs); Apache-2.0 LICENSE; CI: rust job (fmt, clippy `-D warnings`, test, deny), buf
  lint/breaking, kernel-dependency-direction lint (G-01), maturin build smoke job;
  `CONTRIBUTING.md` with branch protection + review rules.
- DoD:
  - [ ] CI green on `cargo build/clippy/test --workspace`, `cargo deny check`, `buf lint`.
  - [ ] Dependency-direction lint fails when a kernel crate imports `transit-*` (proved by a
        temporary red commit in the PR).
  - [ ] `maturin build` produces an installable (stub) wheel in CI.

### SPEC-01 — Canonical fare-event schema v1
- Deps: REPO-01
- Do: JSON Schema + protobuf for the canonical event — identifiers, account/credential refs,
  rider slots, service attributes, source sequencing — with the full J-01 vocabulary (validate, inspection, preselected purchase, reversal, correction, imported
  entitlement, cycle-boundary, price-epoch reference), distance/stop-sequence attributes
  (P-04/P-05), quoted-price attachment (P-10/P-11); ordering + quarantine rules in
  `spec/events.md`.
- DoD:
  - [ ] `buf lint` + breaking baseline pass; Rust codegen compiles.
  - [ ] ≥ 12 example events (one per J-01 type) validate in CI.
  - [ ] Ordering + quarantine rule table in `spec/events.md` with one example each.

### SPEC-02 — Policy package schema v1 (full taxonomy)
- Deps: REPO-01
- Do: author `spec/policy.schema.json` expressing **all** P-01…P-21,
  W-01…W-12, C-01…C-10, J-02…J-07 (details in the taxonomy doc): distance bands, OD matrices,
  stop-count bands, time bands + holiday calendars, direction; window objects (anchor type,
  W-06 expiry modes, clamping, grace, straddle); cap objects (metric, accrual basis, scope,
  nesting accumulation, on-reach incl. tiers/deductibles/block, level selection, precedence);
  pass validity reusing window objects; carnets/stored value; price-schedule indirection; group
  products; embedded tests. **No defaults on money-relevant fields.**
- DoD:
  - [ ] Coverage table `spec/policy-coverage.md` maps every taxonomy ID → JSON pointer; CI fails
        on unmapped IDs.
  - [ ] ≥ 10 archetype example policies (HSL, TfL, Opal, OMNY, SG-distance, D-Ticket, OD-matrix,
        first-use day ticket, billing-cycle, N-of-M) validate in CI.
  - [ ] Negative fixtures: negative price, defaulted accrual basis, undeclared cap precedence,
        missing clamping rule — each rejected.

### SPEC-03 — Decision, ledger, explanation schema v1
- Deps: REPO-01
- Do: protobuf + JSON Schema for Decision (fields per ARCHITECTURE §6, incl. `engine_artifact`
  and `price_epoch_digests`); ledger entry types: debit, credit, entitlement_grant,
  entitlement_expiry, cap_progress, cap_reached, product_replacement, incomplete_journey,
  manual_adjustment, clearing_allocation, period_finalization, period_revision, tier_discount,
  deductible_progress; explanation graph; finality states; semantics per type in
  `spec/ledger.md`.
- DoD: [ ] codegen compiles; [ ] example decision validates; [ ] every ledger type has constant +
  example + one-sentence semantics.

### SPEC-04 — Engine boundary contract (FFI/Wasm)
- Deps: SPEC-01, SPEC-02, SPEC-03
- Do: `SolveRequest`/`SolveResponse` protos; C header `fare_solver.h`; Wasm export contract;
  stable numeric error taxonomy; versioning rules in `spec/ffi.md`.
- DoD: [ ] header compiles `-std=c11 -Wall -Werror`; [ ] error codes enumerated and frozen;
  [ ] `spec/ffi.md` merged.

### SPEC-05 — Conformance format + canonical JSON
- Deps: SPEC-01, SPEC-02, SPEC-03
- Do: `spec/conformance.md` (vector layout `conformance/<family>/<case>/`, expected decision
  bytes, per-family `DERIVATION.md` requirement); `spec/canonical-json.md` (RFC 8785 profile,
  policy/epoch digest computation).
- DoD: [ ] two hand-written vectors parseable by a stub loader; [ ] digest fixtures reproduced by
  an independent script (python/jq) in CI, not only by engine code.

### AGENT-01 — Fare Agent Interop Profile v1 contracts
- Deps: SPEC-01, SPEC-02, SPEC-03, SPEC-05
- Do: author `spec/agent/faip.md` as an application profile over **MCP 2025-11-25** and **A2A
  1.0**; define the stable tool/resource catalog, A2A extension and skill/artifact mappings,
  operation classes (`read | compute | account_mutation | privileged_control`), strict
  input/output schemas, canonical success/error envelopes, media types, scopes, idempotency and
  account-version rules, protocol-version negotiation, discovery documents, and append-only
  invocation-audit schema. Reuse fare schemas by `$ref`/protobuf type; do not duplicate domain
  fields. Natural-language content is non-authoritative and agent metadata never enters
  `SolveRequest`.
- DoD:
  - [ ] Every tool and skill maps to one existing domain operation and declares input schema,
        output schema, operation class, required scope, side-effect semantics, idempotency policy,
        and canonical error codes; CI fails on an incomplete catalog row.
  - [ ] `conformance/agent/` contains hand-authored fixtures for discovery, tool/resource calls,
        A2A task/artifact mapping, version mismatch, structured validation feedback, duplicate
        mutation conflict, hostile free-text/metadata, and byte-preserving decision output.
  - [ ] JSON Schema and protobuf references resolve without copied fare definitions; RFC 8785
        digest fixtures are reproducible by an independent script.
  - [ ] Security profile states that tool annotations/A2A metadata are untrusted, tenant identity
        comes only from credentials, tokens are audience-bound and never passed through, and
        privileged operations cannot bypass established human/two-person approval workflows.

### ENG-01 — Workspace crates skeleton
- Deps: REPO-01
- Do: all crates from ARCHITECTURE §3.5 with documented stub APIs; workspace lints
  (`forbid(unsafe_code)` except `ffi`); `deny.toml`; MSRV pin.
- DoD: [ ] builds + clippy green; [ ] each `lib.rs` states purity contract and taxonomy IDs.

### ENG-02 — `money` crate
- Deps: ENG-01
- DoD: [ ] checked integer arithmetic only, rounding modes incl. per-currency points;
  [ ] property tests (sum associativity, rounding idempotence, overflow always errors);
  [ ] no `f32/f64` (grep-enforced in CI); [ ] 100% branch coverage on rounding.

### ENG-03 — `timebase` crate
- Deps: ENG-01
- Do: mandatory-offset instants; embedded multi-version tzdb; service-day calendar (W-01);
  calendar arithmetic with explicit clamping; holiday calendars.
- DoD: [ ] golden tests for 23h/25h service days, month-end clamp, leap day; [ ] offset-less
  parse is a typed error; [ ] test proves tzdb version selection changes a historical boundary.

### ENG-04 — `windows` crate (W-01…W-12)
- Deps: ENG-03
- DoD: [ ] one property module + one golden file per W-ID (12 each) incl. `CF-EDGE-DST`,
  `CF-EDGE-MONTHCLAMP` fixtures; [ ] W-06 expiry modes (`restart_on_next_use | tile_from_anchor
  | dormant`) covered; [ ] rolling-occupancy bound API (certificate input) tested; [ ] fuzz
  target 10 min in CI cron, no panics.

### DEVX-01 — Conformance byte-equality gate
- Deps: SPEC-05
- Do: CI job: build native + wasm, run all vectors, diff byte equality. (The cloud repo extends
  this to the wazero path against the pinned corpus — see root PLAN gates.)
- DoD: [ ] runs on stub vectors; [ ] proved to fail on a deliberately divergent build.

---

## M1 — Vertical slice

Scope: flat fare (P-01) + minimal zones (P-02) + timed single/transfer reuse (J-03) +
service-day cap with `grant_product` (W-01, C-05) — the HSL-like policy — from YAML to decision,
byte-identical native/Wasm, usable from CLI, **Python**, and a local AI agent through MCP.

Exit: `CF-SYS-HSL` passes native + wasm + Python in CI; the local MCP vertical slice preserves
the same canonical decision bytes; quickstart notebook and agent example run.

### ENG-05 — Policy model + compiler MVP
- Deps: SPEC-02, ENG-02, ENG-03, ENG-04
- DoD: [ ] `fare policy compile` emits IR + digest + real certificate for the M1 subset;
  [ ] out-of-subset constructs fail with machine-readable unsupported-feature errors (test);
  [ ] formatting-invariant digests (canonical JSON test).

### ENG-06 — Journey reconstruction MVP
- Deps: SPEC-01, ENG-03
- DoD: [ ] golden tests: pairing, single-tap, timeout closure, out-of-order replay identical;
  [ ] property: legs invariant under event arrival permutation.

### ENG-07 — Solver kernel MVP
- Deps: ENG-05, ENG-06
- DoD: [ ] `CF-SYS-HSL` + `CF-EDGE-TIEBREAK` pass; [ ] brute-force exactness oracle property test
  (≤ 8 obligations); [ ] ledger prefix-monotonicity property; [ ] determinism under
  iteration-order shuffling; [ ] fuel exhaustion → typed error, never a partial plan.

### ENG-08 — Explanation engine MVP
- Deps: ENG-07
- DoD: [ ] every ledger entry in CF-SYS-HSL walks to ≥ 1 rule + ≥ 1 event; [ ] explanation bytes
  included in conformance equality.

### ENG-09 — FFI + Wasm builds
- Deps: SPEC-04, ENG-07
- DoD: [ ] C smoke test in CI matches CLI output; [ ] wasm byte-identical to native on all
  vectors (DEVX-01); [ ] every `unsafe` block documented in `crates/ffi/UNSAFE.md`.

### ENG-10 — CLI
- Deps: ENG-05, ENG-07, ENG-08
- DoD: [ ] `fare policy compile|digest`, `fare solve`, `fare explain`,
  `fare conformance run` work via proto or JSON stdin/stdout; [ ] demo script in `examples/`
  runs in CI; [ ] `--help` complete.

### AGENT-02 — Local MCP server vertical slice
- Deps: AGENT-01, ENG-10, CONF-01
- Do: add `crates/mcp-server`, a stdio MCP adapter around public compiler/engine APIs with no fare
  logic. Implement M1 `fare.policy.validate`, `fare.policy.compile`, `fare.solve`, and
  `fare.explain` tools plus versioned schema/taxonomy resources. Return the canonical typed domain
  payload in `structuredContent`; any text content is a concise non-authoritative rendering.
- DoD:
  - [ ] MCP initialization, capability negotiation, tool/resource discovery, pagination, calls,
        cancellation, and typed error paths pass `conformance/agent/` through two independent MCP
        clients.
  - [ ] `CF-SYS-HSL` invoked through MCP produces authoritative decision bytes identical to CLI,
        native, Wasm, and Python; request/session IDs and ambient time cannot affect the result.
  - [ ] Unknown fields, float money, offset-less time, missing explicit evaluation time, prompt-
        injection-shaped strings in data fields, and unsupported protocol versions fail with
        stable machine-readable errors and no partial result.
  - [ ] Purity lint proves `engine` and kernel crates do not import `mcp-server`; the adapter has
        no model SDK, network transport, hidden policy defaults, sampling, or autonomous loop.

### PY-01 — Python bindings scaffold
- Deps: SPEC-04, ENG-01 (parallel with ENG-05…08)
- Do: `bindings/python` PyO3 crate + maturin; abi3 ≥ 3.10; wheel matrix (manylinux x86_64/aarch64,
  macOS universal2 or x86_64+arm64, Windows x86_64); `py.typed` + stub skeleton; CI wheel builds.
- DoD: [ ] `pip install` of CI-built wheel + `import fare_solver` + `fs.engine_version()` works
  on all matrix targets; [ ] sdist builds from a clean checkout.

### PY-02 — Core Python API
- Deps: PY-01, ENG-09 (engine crate API), docs/PYTHON-API.md
- Do: implement the normative API: `Policy` (from_yaml/from_dict/from_ir, digest, certificate),
  `Event` constructors + `from_dict`, `Money`, `solve()` with `at=`, `snapshot=`,
  `price_epochs=`, `Decision` (total, ledger, entitlements, plan, explanation, snapshot,
  to_dict), typed exceptions with `.code` and `.issues[*].json_pointer`.
- DoD:
  - [ ] Python conformance runner executes the **full corpus** and asserts decision equality —
        wired into DEVX-01 as a third path.
  - [ ] Naive datetime → immediate typed error (test); float money is unrepresentable (API takes
        int minor units only).
  - [ ] Every example in `docs/PYTHON-API.md` runs as a doctest in CI.
  - [ ] `simulate()` releases the GIL; parallel speedup demonstrated in a benchmark test.

### PY-03 — Typing, docs, examples
- Deps: PY-02
- DoD: [ ] `mypy --strict` passes on stubs + examples; [ ] quickstart README section +
  example notebook (policy authoring with PolicyError feedback loop, cap exploration, pandas
  handoff) executed in CI; [ ] API reference generated and published with the repo docs.

### CONF-01 — M1 conformance families
- Deps: SPEC-05 (authorable immediately)
- Do: `CF-P01`, minimal `CF-P02`, `CF-J03`, `CF-W01`, `CF-C05(grant)`, `CF-SYS-HSL`,
  `CF-EDGE-TIEBREAK`, `CF-EDGE-REPLAY`, `CF-EDGE-DST(W-01)`. Expected values hand-derived per
  family `DERIVATION.md` — never generated from the engine.
- DoD: [ ] ≥ 3 cases per family incl. one adversarial; [ ] derivations reviewed; [ ] pass on
  native + wasm + Python.

---

## M2 — Full transit coverage

Exit: every taxonomy ID has schema + compiler + solver + passing conformance family on native,
Wasm, and Python; all 15 `CF-SYS-*` families pass; adapters import their fixture feeds; the full
local MCP catalog passes agent conformance without changing authoritative domain bytes.

Feature tasks (parallel by family; coordinate only on shared IR review):

### ENG-11 — Zones, OD, geography (P-02 full, P-03)
- DoD: [ ] `CF-P02`, `CF-P03`, `CF-SYS-JP`, `CF-SYS-BART` pass ×3 paths; [ ] 500×500 OD matrix
  compiles within certificate bounds, memory ceiling documented.

### ENG-12 — Distance & stop-count (P-04, P-05)
- DoD: [ ] `CF-P04` (bands, continuous, rounding variants), `CF-P05`, `CF-SYS-SG`,
  `CF-SYS-OPAL`, `CF-SYS-COUNT` pass; [ ] distance-source declaration enforced (negative test).

### ENG-13 — Time bands, calendars, direction (P-08, P-09)
- DoD: [ ] `CF-P08` incl. holiday calendar + declared band-straddle rule, `CF-P09` pass;
  [ ] DST-boundary peak-band vector passes.

### ENG-14 — Full window engine in solver (W-02…W-12)
- Deps: ENG-04
- DoD: [ ] `CF-W02..CF-W12` pass ×3 paths; [ ] rolling policy over real-time occupancy bound is
  rejected for Real-Time profile but solves under Extended — both proven by tests.

### ENG-15 — Full cap semantics (C-01…C-10)
- Deps: ENG-14
- DoD: [ ] `CF-C01..CF-C10` pass (notional-vs-paid nesting, scopes, tiers, deductibles,
  reversal un-reach); [ ] `CF-SYS-TFL`, `CF-SYS-NOFM`, `CF-SYS-GROUP`, `CF-SYS-BILL` pass ×3.

### ENG-16 — Products long tail (P-12…P-18)
- DoD: [ ] category stacking, media pricing, groups, promos-as-events, carnets/stored value,
  W-*-anchored passes pass their `CF-P*` families; [ ] `CF-SYS-DE`, `CF-SYS-GVB`, `CF-SYS-OMNY`
  pass ×3.

### ENG-17 — Penalties, incomplete journeys, upgrades (P-16, J-05)
- DoD: [ ] `CF-P16`, `CF-J05` (max fare → later correction refunds via adjustment) pass;
  [ ] upgrade-cycle policy is a compile error.

### ENG-18 — Dynamic pricing (P-10, P-11)
- Deps: SPEC-06
- DoD: [ ] `CF-SYS-SURGE` passes (epoch rollover mid-journey, replay determinism, missing epoch
  = typed error); [ ] quoted-price events covered; [ ] Python `PriceEpoch` path tested.

### ENG-19 — Multi-operator clearing (P-20, P-21)
- DoD: [ ] post-solve clearing per declared rules; [ ] property: passenger total invariant under
  any clearing rule; [ ] `CF-SYS-NL` passes ×3.

### SPEC-06 — Price-epoch format + signing
- Deps: SPEC-05
- DoD: [ ] epoch schema + digest + Ed25519 signature format merged; [ ] cross-language digest
  fixtures (Rust + independent script).

### ADP-01 — GTFS Fares v2 importer · ADP-02 — NeTEx importer
- Deps: SPEC-02, ENG-05
- DoD (each): [ ] fixture feeds import to valid packages; [ ] semantic-gap report names every
  unrepresentable construct with source element; [ ] round-trip on representable subset;
  [ ] one vendored real-world feed imported in CI.

### CONF-02 — Full conformance corpus
- Deps: CONF-01 (parallel with all ENG-1x)
- DoD: [ ] CI coverage report: every taxonomy ID → ≥ 1 passing family, build fails on unmapped
  IDs; [ ] all 15 `CF-SYS-*` pass ×3 paths; [ ] seeded wrong-price mutation fails ≥ 1 vector
  per family.

### AGENT-03 — Full local MCP catalog + agent conformance runner
- Deps: AGENT-02, CONF-02, ENG-18, ENG-19
- Do: expose the complete local read/compute catalog (`policy.validate|compile|digest`,
  `solve`, `explain`, `simulate`, `conformance.run`) and versioned resources for schemas,
  taxonomy, certificates, price epochs, decisions, ledgers, and explanation graphs; ship a
  protocol conformance runner usable by Cloud and third-party implementations.
- DoD:
  - [ ] Every catalog entry is generated or checked against `spec/agent/`; no implementation-only
        tool, resource, field, or error code exists.
  - [ ] Full fare corpus through MCP equals direct-engine canonical bytes; resource URIs are
        opaque/versioned, bounded, and cannot read arbitrary files.
  - [ ] Fuzz/property tests cover malformed JSON-RPC, schema recursion/size limits, cancellation,
        pagination, duplicate IDs, output-schema validation, and adversarial text/metadata; no
        panic, unbounded allocation, data-dependent tool discovery, or engine state leakage.
  - [ ] Interoperability matrix and executable examples cover at least two independent MCP hosts.

---

## M3 — Edge runtime, hardening, release engineering

### EDGE-01 — Edge runtime packaging
- Deps: ENG-09
- DoD: [ ] signed policy-bundle format (IR + tzdb + epochs + engine pins); [ ] offline
  provisional decisions with encrypted local queue; reconciliation replay test; [ ] p99 ≤ 5 ms
  on reference hardware for the certified envelope, benchmark committed to `docs/perf/`.

### SEC-01 — Supply chain
- Deps: REPO-01
- DoD: [ ] release workflow emits SBOM + signed artifacts + provenance (SLSA L3 target) for
  crates, wasm, C libs, **and wheels**; [ ] cargo-deny + osv scanning gates; [ ] fuzz corpus
  (policy parser, event parser, solver, window engine) in scheduled CI — 0 crashes for 14
  consecutive days before any beta tag.

### AGENT-04 — Agent adapter packaging and release hardening
- Deps: AGENT-03, SEC-01
- DoD: [ ] `fare-mcp` binary is included in signed releases, SBOMs, provenance, and install docs;
  [ ] default launch is stdio with no listening socket and rejects client roots/arbitrary file
  URIs;
  [ ] release gate runs the FAIP conformance corpus against packaged artifacts; [ ] protocol and
  FAIP versions are reported independently and compatibility policy is documented.

### DEVX-02 — Release engineering
- DoD: [ ] one-command versioned release: crates + `fare` CLI + wasm artifact (digest published)
  + C libs + PyPI wheels, all signed, versions in lockstep; [ ] conformance gate is a release
  blocker; [ ] reproducible wasm build verified on two independent builders (byte-identical).

### PY-04 — PyPI release automation
- Deps: PY-03, DEVX-02
- DoD: [ ] tagged release publishes wheels + sdist to PyPI via trusted publishing; [ ] install
  test from PyPI in a clean venv runs the conformance smoke; [ ] CHANGELOG entry generated.

---

## M4 — Generalization

### GEN-01 — Kernel purity audit
- Deps: M2 complete
- DoD: [ ] G-01 dependency lint still green; [ ] kernel public APIs reviewed for transit
  vocabulary leaks (checklist in `../docs/GENERALIZATION.md`); [ ] kernel docs read as a
  standalone usage-cap solver.

### GEN-02 — Second vertical proof (tolling demo)
- Deps: GEN-01
- DoD: [ ] `verticals/tolling-demo` uses only kernel crates (attribute schema + trivial
  obligation generation); [ ] demo policy: per-gantry charges, W-01 daily + W-03 monthly caps,
  C-10 deductible variant; [ ] `CF-VERT-TOLL` passes ×3 paths; [ ] **zero kernel diffs** in the
  PR (diff-checked); [ ] FAIP exposes the tolling demo's typed compute operations through the
  same profile with zero kernel and protocol-core diffs.

### GEN-03 — Vertical authoring guide
- DoD: [ ] step-by-step "build a vertical" chapter in `../docs/GENERALIZATION.md`, signed off by
  the GEN-02 implementer (not the guide author).

---

## Standing rules

1. **Spec-first:** taxonomy ID → schema → hand-derived conformance vector → engine → bindings.
   PRs implementing semantics without a vector are rejected.
2. **Byte-equality is correctness:** native, Wasm, and Python must agree on every vector; the
   DEVX-01 gate is never skippable. (The cloud wazero path is gated in the root PLAN.)
3. **No approximation, ever.** Unsupported/over-budget policies fail loudly.
4. **Agent adapters are typed boundary adapters only.** No model call, free-text parsing, agent
   metadata, session state, wall clock, or authorization decision may enter fare semantics.
5. **Money and window code needs two reviewers**, one of whom ran the relevant `CF-*` families
   locally and says so in the review.
6. **Every task's DoD checklist goes in its PR description**, ticked, with CI links.
7. **Git discipline** (see AGENTS.md): commit at every green coherent step with conventional
   messages carrying the task ID; one logical change per commit; worktrees only when parallel
   work truly requires them.
