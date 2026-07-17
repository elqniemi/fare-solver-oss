//! Exact, domain-neutral obligation solver for C-01..C-10 and G-01..G-04.
//!
//! This pure kernel crate uses deterministic ordered state and never approximates a result.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
