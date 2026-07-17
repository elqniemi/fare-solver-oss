# Native/Wasm conformance gate

The DEVX-01 gate builds and executes two independent targets over every committed conformance case:

- the native `conformance-native` binary; and
- a `wasm32-unknown-unknown` module hosted by Node's WebAssembly runtime.

Both emit Fare Solver JCS Decision bytes. `compare-conformance-outputs.py` compares each path with
the canonical bytes of the hand-authored `expected-decision.json`, then compares native and Wasm
directly. Missing and extra cases are failures. CI also builds a feature-selected Wasm module that
changes one output byte and proves the same equality comparator raises `ByteMismatch`.

## Current evaluator boundary

The current evaluator is deliberately named `fixture_backed_stub_cases`. At build time it parses
the hand-authored expected Decision objects, enforces the integer-only JCS subset, and embeds their
canonical bytes. Native and Wasm then exercise corpus discovery, target compilation, Wasm
instantiation and exports, canonical serialization, full-case enumeration, and exact byte
comparison.

This stub does **not** solve fares, decode `SolveRequest`, validate compiled IR, reconstruct
journeys, optimize a plan, or prove native/Wasm solver equivalence. The conformance-only Wasm
exports exist only under the `conformance-stub` Cargo feature and are absent from release builds.

ENG-07 replaces the fixture-backed evaluator with the engine's pure `SolveRequest -> SolveResponse`
evaluation in the native and Wasm adapters. The corpus format, expected bytes, hosts, equality
comparator, and deliberate-divergence proof remain unchanged. The gate must not be described as
solver conformance until that replacement lands.

