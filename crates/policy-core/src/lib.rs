//! Domain-neutral policy IR and complexity certificates for G-01..G-04.
//!
//! Compilation is deterministic and operates only on caller-supplied bytes and embedded data.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
