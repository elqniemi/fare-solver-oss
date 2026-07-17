//! Embed canonical hand-authored Decision bytes for the temporary DEVX-01 transport stub.

use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn sorted_directories(path: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut directories = fs::read_dir(path)?
        .map(|entry| entry.map(|value| value.path()))
        .collect::<Result<Vec<_>, _>>()?;
    directories.retain(|entry| entry.is_dir());
    directories.sort();
    Ok(directories)
}

fn validate_jcs_subset(value: &Value) -> Result<(), Box<dyn Error>> {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        Value::Number(number) => {
            let in_range = number.as_i64().map_or_else(
                || {
                    number
                        .as_u64()
                        .is_some_and(|value| value <= MAX_SAFE_INTEGER)
                },
                |value| value.unsigned_abs() <= MAX_SAFE_INTEGER,
            );
            if in_range && !number.is_f64() {
                Ok(())
            } else {
                Err("expected Decision contains a float or unsafe-range integer".into())
            }
        }
        Value::Array(items) => {
            for item in items {
                validate_jcs_subset(item)?;
            }
            Ok(())
        }
        Value::Object(properties) => {
            for (key, item) in properties {
                if !key.is_ascii() {
                    return Err("stub build accepts only ASCII Decision property names".into());
                }
                validate_jcs_subset(item)?;
            }
            Ok(())
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let manifest_directory = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let corpus = manifest_directory.join("../../conformance");
    println!("cargo:rerun-if-changed={}", corpus.display());

    let mut generated = String::from("pub(super) const CASES: &[StubCase] = &[\n");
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
            let expected_path = case.join("expected-decision.json");
            let expected: Value = serde_json::from_slice(&fs::read(&expected_path)?)?;
            validate_jcs_subset(&expected)?;
            let canonical = serde_json::to_vec(&expected)?;
            let identity = format!("{family_name}/{case_name}");
            generated.push_str(&format!(
                "    StubCase {{ identity: {identity:?}, expected_decision: &{canonical:?} }},\n"
            ));
        }
    }
    generated.push_str("];\n");

    let output = PathBuf::from(std::env::var("OUT_DIR")?).join("stub_vectors.rs");
    fs::write(output, generated)?;
    Ok(())
}
