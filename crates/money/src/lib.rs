//! Exact integer minor-unit money primitives for P-01..P-21 and C-01..C-10.
//!
//! This pure kernel crate performs no I/O and has no access to clocks, randomness, or the
//! environment.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
