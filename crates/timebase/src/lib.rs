//! Deterministic time and calendar primitives for W-01..W-12.
//!
//! This pure kernel crate uses only explicit instants and embedded, versioned timezone data.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
