//! Python boundary for the pure fare-solver engine.
//!
//! This crate contains marshaling only; fare semantics remain in the engine.

use pyo3::prelude::*;

/// Return the engine version linked into this extension.
#[pyfunction]
#[must_use]
fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[pymodule]
fn _fare_solver(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(engine_version, module)?)?;
    Ok(())
}
