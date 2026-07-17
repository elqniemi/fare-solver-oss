# fare-solver for Python

Python bindings for the exact, deterministic fare-solver engine.

The package is named `fare-solver` and imported as `fare_solver`. It contains no fare logic: the
extension marshals Python values to the same Rust engine used by the native and Wasm interfaces.
The PY-01 scaffold exposes only the linked engine version:

```python
import fare_solver as fs

assert fs.engine_version() == "0.1.0"
```

The complete normative API is documented in `docs/PYTHON-API.md` in the source repository.
