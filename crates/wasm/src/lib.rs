//! WebAssembly boundary for the pure fare-solver engine.

#![forbid(unsafe_code)]

/// Return the engine's semantic version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}
