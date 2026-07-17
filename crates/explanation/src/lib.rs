//! Domain-neutral proof graph for ledger and solver decisions under G-01.
//!
//! Graph construction is deterministic and depends only on explicit solver evidence.

#![forbid(unsafe_code)]

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");
