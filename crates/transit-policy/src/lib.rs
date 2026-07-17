//! Transit policy compiler for P-01..P-21, W-01..W-12, C-01..C-10, and J-02..J-07.
//!
//! Compilation is deterministic and rejects unsupported policies explicitly.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
