//! Pure window-boundary evaluation for W-01..W-12.
//!
//! Inputs supply all time and policy context. The crate performs no I/O and never reads an OS
//! timezone database.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
