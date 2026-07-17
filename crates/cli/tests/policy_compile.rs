//! CLI acceptance tests for `fare policy compile`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn compile_emits_ir_digests_and_certificate() {
    let directory = match tempfile::tempdir() {
        Ok(directory) => directory,
        Err(error) => panic!("temporary directory failed: {error}"),
    };
    let output_path = directory.path().join("policy.fsir");
    let policy_path = repository().join("conformance/CF-SYS-HSL/ab-single/policy.json");
    let output = match Command::new(env!("CARGO_BIN_EXE_fare"))
        .args(["policy", "compile"])
        .arg(policy_path)
        .args(["--out"])
        .arg(&output_path)
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("fare execution failed: {error}"),
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("metadata JSON failed: {error}"),
    };
    assert_eq!(metadata["resource_certificate"]["profile"], "real-time-m1");
    assert_eq!(metadata["resource_certificate"]["product_count"], 2);
    assert_eq!(
        metadata["authored_policy_digest"].as_str().map(str::len),
        Some(71)
    );
    assert_eq!(
        metadata["compiled_ir_digest"].as_str().map(str::len),
        Some(71)
    );
    let ir = match fs::read(output_path) {
        Ok(bytes) => bytes,
        Err(error) => panic!("IR read failed: {error}"),
    };
    assert!(ir.starts_with(b"FSIR\0\x01"));
}

#[test]
fn unsupported_policy_exits_with_machine_readable_issue() {
    let directory = match tempfile::tempdir() {
        Ok(directory) => directory,
        Err(error) => panic!("temporary directory failed: {error}"),
    };
    let output = match Command::new(env!("CARGO_BIN_EXE_fare"))
        .args(["policy", "compile"])
        .arg(repository().join("spec/examples/policies/singapore-distance.json"))
        .args(["--out"])
        .arg(directory.path().join("policy.fsir"))
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("fare execution failed: {error}"),
    };
    assert_eq!(output.status.code(), Some(2));
    let error: serde_json::Value = match serde_json::from_slice(&output.stderr) {
        Ok(value) => value,
        Err(parse_error) => panic!("error JSON failed: {parse_error}"),
    };
    assert_eq!(error["error"], "policy_compile_failed");
    assert!(error["issues"].as_array().is_some_and(|issues| {
        issues.iter().any(|issue| {
            issue["code"] == "UNSUPPORTED_FEATURE"
                && issue["json_pointer"] == "/price_schedules/0/base/kind"
                && issue["taxonomy_id"] == "P-04"
        })
    }));
}
