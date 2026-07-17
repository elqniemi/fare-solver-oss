//! Assembled pure fare-solving pipeline for P-*, W-*, C-*, and J-* semantics.
//!
//! The engine accepts caller-supplied policy, events, epochs, snapshot, and evaluation time. It
//! performs no network, filesystem, clock, random, or environment access at runtime.

#![forbid(unsafe_code)]

mod m1;
mod protobuf;

pub use m1::{solve_authored_json, solve_ir, solve_json, EngineError};
pub use protobuf::{solve as solve_protobuf, BoundaryError, ABI_MAJOR, ABI_MINOR};

/// Return the engine version embedded at build time.
#[must_use]
pub const fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
