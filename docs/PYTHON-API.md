# `fare-solver` Python API Specification

**Status:** Normative for the `bindings/python` implementation (PLAN tasks PY-01…PY-04).
Package name on PyPI: **`fare-solver`**; import name **`fare_solver`**. Built with PyO3 + maturin,
abi3 wheels for CPython ≥ 3.10 on Linux (x86_64/aarch64, manylinux), macOS (x86_64/arm64), and
Windows (x86_64). Zero runtime dependencies.

## Design principles

1. **Same engine, same answers.** The bindings wrap the exact `engine` crate used by the CLI,
   Wasm, and Cloud. The Python conformance test runs the full `conformance/` corpus and asserts
   decision equality with the committed expected bytes. No fare logic in Python — ever.
2. **Small surface, obvious flow:** `compile → solve → explain`. Three core types do the work:
   `Policy`, `Event`, `Decision`. Everything else is supporting data.
3. **Honest types.** Money is integer minor units + currency (never float). Timestamps require a
   UTC offset: aware `datetime` or RFC 3339 string with offset; naive datetimes raise
   immediately. All returned objects are immutable and picklable, with `__repr__`, `__eq__`, and
   `.to_dict()`.
4. **No hidden I/O.** Only `*_path` constructors touch the filesystem; nothing touches the
   network or the wall clock. `solve()` takes an explicit `at=` evaluation time.
5. **Typed errors** mirroring the FFI error taxonomy — exceptions carry machine-readable codes
   and source locations, so policy authoring in a notebook gives actionable feedback.
6. **Fully typed.** Complete `.pyi` stubs shipped in the wheel (`py.typed`); the doc examples are
   type-checked with `mypy --strict` in CI.

## The API

```python
import fare_solver as fs

# ── Compile a policy ──────────────────────────────────────────────────────────
policy = fs.Policy.from_yaml_path("hsl-like.yaml")     # or .from_yaml(str), .from_dict(dict)
policy.digest              # "sha256:…" (canonical-JSON digest, same as CLI)
policy.ir_digest           # compiled IR digest
policy.certificate         # ComplexityCertificate(profile="real-time", max_entitlements=…, …)
policy.currency            # "EUR"
policy.timezone            # "Europe/Helsinki"; policy.tzdb_version -> "2026a"
policy.save_ir("hsl.fsir") # compiled IR round-trip: fs.Policy.from_ir_path("hsl.fsir")

# ── Build events ──────────────────────────────────────────────────────────────
events = [
    fs.Event.validate(
        at="2026-07-16T08:00:00+03:00",       # str with offset, or aware datetime
        stop="stop-456", zones=["A", "B"], mode="metro", route="M1",
        operator="operator-1", source_sequence=1,
    ),
    fs.Event.validate(at="2026-07-16T11:00:00+03:00", zones=["B"], source_sequence=2),
]
# Full generality: fs.Event.from_dict({...}) accepts the canonical event schema verbatim
# (rider_slots, credential_ref, source sequences, reversals, corrections, imported passes, …).
# Convenience constructors fill event_id/account refs with deterministic test-friendly values
# unless given.

# ── Solve ─────────────────────────────────────────────────────────────────────
decision = fs.solve(policy, events, at="2026-07-16T23:59:00+03:00")

decision.total                     # Money(amount_minor=800, currency="EUR"); str() -> "8.00 EUR"
decision.ledger_delta              # LedgerDelta(debit=Money(...), credit=Money(...))
decision.ledger                    # tuple[LedgerEntry, ...] — typed entries incl. cap_progress…
decision.entitlements              # tuple[Entitlement, ...] with valid_from/valid_until
decision.plan                      # tuple[PlanStep, ...] — obligation → covering action
decision.coverage_status           # "covered" | "not_covered" | ...
decision.explanation.summary_code  # e.g. "DAILY_CAP_REACHED"
print(decision.explain())          # human-readable proof tree (rule IDs + event IDs per charge)
decision.to_dict()                 # exact SolveResponse per spec (JSON-safe)

# ── Incremental / online evaluation ───────────────────────────────────────────
snap = decision.snapshot                                   # opaque bytes, persistable
later = fs.solve(policy, more_events, snapshot=snap, at=later_time)

# ── Dynamic pricing (P-10/P-11) ───────────────────────────────────────────────
epoch = fs.PriceEpoch.from_json_path("epoch-2026-07-16.json")
decision = fs.solve(policy, events, price_epochs=[epoch], at=...)

# ── What-if quoting and batch simulation ──────────────────────────────────────
quote = fs.solve(policy, events + [candidate_event], at=...)        # quoting IS solving
results = fs.simulate(policy, histories, at=..., on_error="collect")
# histories: Iterable[Sequence[Event]] → list[Decision | SolveError]; releases the GIL,
# parallel across accounts

# ── Conformance and debugging ─────────────────────────────────────────────────
fs.engine_version()        # "1.0.0"; fs.engine_artifact_digest() -> wasm-equivalent build digest
fs.conformance.run("path/to/conformance")   # verify an install reproduces the corpus
```

### M1 event support

Use `Event.validate` for single-tap boardings. Assign distinct source sequences
to different events from the same source. Resubmit an identical event for a
retry. The `tap_in`, `tap_out` and `purchase` constructors represent other
J-01 facts. Passing them to the M1 solver raises `EventError`. See the
[supported operations](../spec/policy-ir.md#m1-semantic-profile) for reversals
and imported entitlements.

Provide all traversed zones in sorted order for zone-based policies and a
mode for mode-restricted products. Missing or malformed fare inputs raise
`EventError` on solve. Do not attach quoted prices, rider slots, distance
observations or stop counts to a single-tap boarding.

### Stateless boarding quotes

`fs.solve_request(policy: Policy, request: bytes) -> bytes` validates an
[edge request](../spec/edge.md) and returns canonical provisional Decision bytes.
The Rust call releases the GIL and shares only the immutable policy. It raises
`fs.Error` with the [numeric boundary code](../spec/ffi.md) on rejection.
The caller owns persistence and replay. Network access is optional and external
to the wheel. Call `policy.prepare_requests()` at worker startup to load the
executable policy, service calendars and shared event validator before readiness.
This operation is idempotent and reports setup failures as `fs.Error`.

### Exceptions

```text
fare_solver.Error                      # base; .code (stable int, per spec/ffi.md), .to_dict()
├── PolicyError                        # schema/semantic compile failure; .issues: list[Issue]
│                                      #   Issue(code, message, json_pointer, taxonomy_id?)
├── UnsupportedFeatureError(PolicyError)  # valid but outside the declared profile; lists constructs
├── EventError                         # bad event: missing offset, unknown fields, ordering
├── BudgetExceededError                # fuel/memory bound hit (policy vs profile mismatch)
└── InternalError                      # engine bug; always reportable, never a wrong fare
```

`PolicyError.issues[*].json_pointer` points into the authored document so notebooks and editors
can show the offending line. Nothing ever returns a partial or approximate decision.

### Supporting types (all frozen, `__slots__`, picklable)

`Money(amount_minor: int, currency: str)` with `+`, `-`, comparison (same-currency only;
cross-currency raises), `format()`.
`ComplexityCertificate`, `Entitlement`, `LedgerEntry` (tagged union via `.type`), `PlanStep`,
`Explanation` (walkable node graph: `.nodes`, `.for_ledger_entry(entry_id)`), `Snapshot` (opaque,
`bytes(snap)`), `PriceEpoch`, `Issue`, `SolveError`.

### Explicitly out of scope for the bindings

No ledger persistence, no HTTP client, no policy registry — that is Cloud (or the user's own
storage). No pandas/numpy dependency; `Decision.to_dict()` output is designed to feed
`pandas.json_normalize` cleanly, and an example notebook shows the pattern.

## Quality bar (enforced by PLAN DoD)

- Python conformance run = full corpus equality, in CI, on every supported platform wheel.
- `mypy --strict` passes on stubs and every doc example; doctests run in CI.
- Import-to-first-solve ≤ 5 lines (the quickstart above); no configuration objects, no builders.
- Wheel builds are reproducible and signed alongside the Rust release artifacts (DEVX tasks).
- Semantic versioning in lockstep with the engine: `fare-solver` X.Y.Z wraps engine X.Y.Z.

## Executable M1 smoke example

The following example is executed with Python's doctest runner from the repository root:

```python
>>> from pathlib import Path
>>> import json
>>> import fare_solver as fs
>>> case = Path("conformance/CF-P01/flat-single")
>>> policy = fs.Policy.from_json_path(case / "policy.json")
>>> events = [fs.Event.from_dict(value) for value in json.loads((case / "events.json").read_text())]
>>> decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")
>>> decision.total == fs.Money(300, "EUR")
True
>>> decision.explanation.summary_code
'FLAT_FARE_SELECTED'

```
