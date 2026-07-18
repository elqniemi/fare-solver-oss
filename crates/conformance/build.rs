//! Embed conformance inputs for the no-filesystem Wasm runner.

use serde_json::Value;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

fn sorted_directories(path: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut directories = fs::read_dir(path)?
        .map(|entry| entry.map(|value| value.path()))
        .collect::<Result<Vec<_>, _>>()?;
    directories.retain(|entry| entry.is_dir());
    directories.sort();
    Ok(directories)
}

fn submitted_events(case: &Path, manifest: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let events: Vec<Value> = serde_json::from_slice(&fs::read(case.join("events.json"))?)?;
    let by_id = events
        .iter()
        .map(|event| {
            let id = event
                .get("event_id")
                .and_then(Value::as_str)
                .ok_or("event_id is absent")?;
            Ok((id, event))
        })
        .collect::<Result<BTreeMap<_, _>, Box<dyn Error>>>()?;
    let order = manifest.get("submission_order").and_then(Value::as_array);
    match order {
        Some(order) => order
            .iter()
            .map(|id| {
                let id = id.as_str().ok_or("submission event ID is not text")?;
                by_id
                    .get(id)
                    .map(|event| (*event).clone())
                    .ok_or_else(|| format!("submission event is unknown: {id}").into())
            })
            .collect(),
        None => Ok(events),
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let manifest_directory = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let corpus = manifest_directory.join("../../conformance");
    println!("cargo:rerun-if-changed={}", corpus.display());

    let mut generated = String::from("pub(super) const CASES: &[EmbeddedCase] = &[\n");
    for family in sorted_directories(&corpus)? {
        let family_name = family
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or("family name is not UTF-8")?;
        if family_name == "agent" {
            continue;
        }
        for case in sorted_directories(&family)? {
            let case_name = case
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .ok_or("case name is not UTF-8")?;
            let manifest: Value = serde_json::from_slice(&fs::read(case.join("case.json"))?)?;
            let evaluation_time = manifest
                .get("evaluation_at")
                .and_then(Value::as_str)
                .ok_or("evaluation_at is absent")?;
            let policy: Value = serde_json::from_slice(&fs::read(case.join("policy.json"))?)?;
            let policy_json = serde_json::to_vec(&policy)?;
            let events_json = serde_json::to_vec(&submitted_events(&case, &manifest)?)?;
            let compiled_ir = fs::read(case.join("compiled-ir.bin"))?;
            let identity = format!("{family_name}/{case_name}");
            generated.push_str(&format!(
                "    EmbeddedCase {{ identity: {identity:?}, policy_json: &{policy_json:?}, compiled_ir: &{compiled_ir:?}, events_json: &{events_json:?}, evaluation_time: {evaluation_time:?} }},\n"
            ));
        }
    }
    generated.push_str("];\n");

    let output = PathBuf::from(std::env::var("OUT_DIR")?).join("embedded_vectors.rs");
    fs::write(output, generated)?;
    Ok(())
}
