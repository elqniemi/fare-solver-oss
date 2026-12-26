# Decision byte equality

The release gate uses hand-derived [conformance vectors](../conformance/) as the
reference. Every case has a policy, frozen compiled IR, accepted events, an explicit
evaluation instant and an expected Decision. A manifest can specify late or repeated
submissions. The [shared loader](../crates/conformance/src/loader.rs) resolves those IDs
before evaluation. Expected answers never come from the engine.

* The [native runner](../crates/conformance/src/bin/conformance-native.rs) recompiles
  authored M1 policies, requires exact equality with frozen FSIR and solves the submitted
  history with the Rust engine.
* The [Wasm host](../scripts/run-wasm-conformance.mjs) runs a module built with the
  `conformance` feature. Its build script embeds only case inputs. The module checks
  authored identity and executes the same engine on frozen IR without a filesystem or
  policy compiler. The test exports are absent from ordinary builds.
* The wheel suite calls `fare_solver.conformance.run` on the complete corpus. Linux
  also checks each supported boarding fixture through the strict worker request API.
  That API rejects event types outside its [boarding profile](../spec/edge.md).

The original imported-entitlement case predates executable FSIR. Native, Python and
Wasm retain its event-only operation. It grants the imported entitlement for zero
charge and requires no fare search.

[CI](../.github/workflows/ci.yml) runs the [independent comparator](../scripts/compare-conformance-outputs.py)
on the native and Wasm output directories. It checks case membership and exact canonical
Decision bytes against the hand-authored reference and across both targets. A second
Wasm build deliberately alters one output byte. The comparator must detect that
difference. [Schema and arithmetic checks](../scripts/validate-conformance-vectors.py)
run independently of the binaries.
