//! CLI acceptance tests for the complete M1 command surface.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn case_file(name: &str) -> PathBuf {
    repository()
        .join("conformance/CF-P01/flat-single")
        .join(name)
}

#[test]
fn help_lists_complete_command_surface() {
    let output = Command::new(env!("CARGO_BIN_EXE_fare"))
        .arg("--help")
        .output()
        .expect("fare help must execute");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for command in [
        "policy compile",
        "policy digest",
        "fare solve",
        "fare explain",
        "conformance run",
    ] {
        assert!(stdout.contains(command), "help omitted {command}");
    }
}

#[test]
fn solve_and_explain_emit_exact_json() {
    let common = [
        case_file("policy.json"),
        case_file("events.json"),
        PathBuf::from("--at"),
        PathBuf::from("2026-03-10T08:30:00+02:00"),
    ];
    let solved = Command::new(env!("CARGO_BIN_EXE_fare"))
        .arg("solve")
        .args(&common)
        .output()
        .expect("fare solve must execute");
    assert!(
        solved.status.success(),
        "{}",
        String::from_utf8_lossy(&solved.stderr)
    );
    let decision: serde_json::Value =
        serde_json::from_slice(&solved.stdout).expect("solve output must be JSON");
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        300
    );

    let explained = Command::new(env!("CARGO_BIN_EXE_fare"))
        .arg("explain")
        .args(&common)
        .output()
        .expect("fare explain must execute");
    assert!(explained.status.success());
    let explanation: serde_json::Value =
        serde_json::from_slice(&explained.stdout).expect("explain output must be JSON");
    assert_eq!(explanation, decision["explanation"]);
}

#[test]
fn conformance_command_executes_complete_corpus() {
    let output = Command::new(env!("CARGO_BIN_EXE_fare"))
        .args(["conformance", "run"])
        .output()
        .expect("fare conformance must execute");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "conformance: 28 cases passed\n"
    );
}
