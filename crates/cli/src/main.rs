//! Command-line boundary for fare-solver compilation, solving, explanation, and conformance.

#![forbid(unsafe_code)]

fn main() {
    println!("fare {}", fare_solver_engine::engine_version());
}
