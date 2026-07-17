//! Deterministic transit journey reconstruction for J-01..J-07.
//!
//! Event ordering and evaluation time are supplied explicitly; this crate reads no clocks.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
