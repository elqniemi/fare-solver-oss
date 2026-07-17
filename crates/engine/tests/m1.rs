//! Executable M1 corpus equality tests for the assembled engine.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn case(family: &str, name: &str) -> Result<(Value, Value), Box<dyn Error>> {
    let directory = corpus().join(family).join(name);
    let manifest: Value = serde_json::from_slice(&fs::read(directory.join("case.json"))?)?;
    let actual = fare_solver_engine::solve_authored_json(
        &fs::read(directory.join("policy.json"))?,
        &fs::read(directory.join("compiled-ir.bin"))?,
        &fs::read(directory.join("events.json"))?,
        manifest["evaluation_at"]
            .as_str()
            .ok_or("evaluation_at is absent")?,
    )?;
    let actual: Value = serde_json::from_slice(&actual)?;
    let expected: Value =
        serde_json::from_slice(&fs::read(directory.join("expected-decision.json"))?)?;
    Ok((actual, expected))
}

#[test]
fn flat_single_executes_from_policy_and_events() -> Result<(), Box<dyn Error>> {
    let (actual, expected) = case("CF-P01", "flat-single")?;
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn complete_m1_corpus_executes_from_policy_and_events() -> Result<(), Box<dyn Error>> {
    for family in fs::read_dir(corpus())? {
        let family = family?;
        let family_name = family.file_name().to_string_lossy().into_owned();
        if !family_name.starts_with("CF-") {
            continue;
        }
        for entry in fs::read_dir(family.path())? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let (actual, expected) = case(&family_name, &name)?;
            assert_eq!(actual, expected, "{family_name}/{name}");
        }
    }
    Ok(())
}

#[test]
fn imported_entitlement_contract_executes_without_fare_inference() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-J01/imported-entitlement");
    let manifest: Value = serde_json::from_slice(&fs::read(directory.join("case.json"))?)?;
    let actual = fare_solver_engine::solve_authored_json(
        &fs::read(directory.join("policy.json"))?,
        &fs::read(directory.join("compiled-ir.bin"))?,
        &fs::read(directory.join("events.json"))?,
        manifest["evaluation_at"]
            .as_str()
            .ok_or("evaluation_at is absent")?,
    )?;
    let actual: Value = serde_json::from_slice(&actual)?;
    let expected: Value =
        serde_json::from_slice(&fs::read(directory.join("expected-decision.json"))?)?;
    assert_eq!(actual, expected);
    Ok(())
}
