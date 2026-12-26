//! Assembled pure fare-solving pipeline for P-*, W-*, C-*, and J-* semantics.
//!
//! The engine accepts caller-supplied policy, events, epochs, snapshot, and evaluation time. It
//! performs no network, filesystem, clock, random, or environment access at runtime.

#![forbid(unsafe_code)]

mod decision;
mod events;
mod m1;
mod protobuf;

pub use decision::Outcome as Decision;

#[cfg(feature = "conformance")]
pub use m1::solve_conformance_json;
#[cfg(feature = "compiler")]
pub use m1::{solve_authored_json, solve_json, PreparedPolicy};
pub use m1::{solve_ir, EngineError};
pub use protobuf::{solve as solve_protobuf, BoundaryError, ABI_MAJOR, ABI_MINOR};

/// Return the engine version embedded at build time.
#[must_use]
pub const fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
