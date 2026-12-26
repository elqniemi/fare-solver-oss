//! Embed the exact same submitted histories as the native conformance runner.

#[path = "src/loader.rs"]
pub mod loader;

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?).join("../../conformance");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut generated = String::from("pub(super) const CASES: &[EmbeddedCase] = &[\n");
    for case in loader::load_corpus(&root)? {
        writeln!(
            generated,
            "EmbeddedCase {{ identity: {:?}, policy_json: {:?}.as_bytes(),
             compiled_ir: include_bytes!({:?}), events_json: {:?}.as_bytes(), evaluation_time: {:?} }},",
            case.identity(),
            serde_json::to_string(&case.policy)?,
            case.directory.join("compiled-ir.bin"),
            serde_json::to_string(&case.submitted_events)?,
            case.manifest.evaluation_at
        )?;
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(std::env::var("OUT_DIR")?).join("embedded_vectors.rs"),
        generated,
    )?;
    Ok(())
}
