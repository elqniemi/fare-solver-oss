//! C ABI boundary for the pure fare-solver engine.
//!
//! Unsafe operations are permitted only in this crate and must be documented in `UNSAFE.md`.

/// Return the engine's semantic version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}
