//! Generates Rust bindings as a compile-time contract smoke test.

use std::error::Error;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let proto_root = manifest_dir.join("../proto");
    let event_proto = proto_root.join("fare_solver/v1/event.proto");
    let decision_proto = proto_root.join("fare_solver/v1/decision.proto");
    let engine_proto = proto_root.join("fare_solver/v1/engine.proto");
    let version_proto = proto_root.join("fare_solver/v1/version.proto");
    let agent_proto = proto_root.join("fare_solver/agent/v1/faip.proto");
    let protoc = protoc_bin_vendored::protoc_bin_path()?;

    std::env::set_var("PROTOC", protoc);
    prost_build::Config::new().compile_protos(
        &[
            event_proto,
            decision_proto,
            engine_proto,
            version_proto,
            agent_proto,
        ],
        &[proto_root],
    )?;
    println!("cargo:rerun-if-changed=../proto/fare_solver/v1/event.proto");
    println!("cargo:rerun-if-changed=../proto/fare_solver/v1/decision.proto");
    println!("cargo:rerun-if-changed=../proto/fare_solver/v1/engine.proto");
    println!("cargo:rerun-if-changed=../proto/fare_solver/v1/version.proto");
    println!("cargo:rerun-if-changed=../proto/fare_solver/agent/v1/faip.proto");
    Ok(())
}
