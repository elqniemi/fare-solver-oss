# fare-solver for Python

Python bindings for the exact, deterministic Fare Solver engine. The package contains no fare
logic: it marshals typed values to the same Rust engine used by native, C, Wasm, and managed hosts.

```python
from pathlib import Path
import json
import fare_solver as fs

case = Path("conformance/CF-P01/flat-single")
policy = fs.Policy.from_json_path(case / "policy.json")
events = [fs.Event.from_dict(value) for value in json.loads((case / "events.json").read_text())]
decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")

assert decision.total == fs.Money(300, "EUR")
assert decision.explanation.summary_code == "FLAT_FARE_SELECTED"
```

Money accepts integer minor units only, timestamps require an explicit UTC offset, all core values
are immutable, and policy failures include machine-readable issues with JSON Pointers. Compiled IR
round-trips with `Policy.save_ir()` and `Policy.from_ir_path()`.

Run the installed engine against the complete contract corpus with:

```python
passed_cases = fs.conformance.run("conformance")
```

The normative API and error taxonomy are documented in `docs/PYTHON-API.md`; the public signatures
are published in the generated `docs/PYTHON-REFERENCE.md`.
