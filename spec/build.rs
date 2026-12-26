//! Generates Rust bindings as a compile-time contract smoke test.

use std::error::Error;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from("proto");
    let files = [
        "fare_solver/v1/event.proto",
        "fare_solver/v1/decision.proto",
        "fare_solver/v1/engine.proto",
        "fare_solver/v1/version.proto",
        "fare_solver/agent/v1/faip.proto",
    ]
    .map(|path| root.join(path));
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    prost_build::Config::new().compile_protos(&files, &[root])?;
    Ok(())
}
