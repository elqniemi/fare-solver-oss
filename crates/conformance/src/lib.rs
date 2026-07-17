//! Conformance corpus loading and native runner support for all `CF-*` families.

#![forbid(unsafe_code)]

/// Return the linked engine version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}
