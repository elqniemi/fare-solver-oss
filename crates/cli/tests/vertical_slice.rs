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
    let output = match Command::new(env!("CARGO_BIN_EXE_fare"))
        .arg("--help")
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("fare help failed: {error}"),
    };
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
fn solve_and_explain_emit_exact_json_from_file_or_stdin() -> Result<(), Box<dyn std::error::Error>>
{
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(case_file("expected-decision.json"))?)?;
    for (command, value) in [("solve", &expected), ("explain", &expected["explanation"])] {
        for input in [case_file("events.json"), PathBuf::from("-")] {
            let output = Command::new(env!("CARGO_BIN_EXE_fare"))
                .arg(command)
                .arg(case_file("policy.json"))
                .arg(input)
                .args(["--at", "2026-03-10T08:30:00+02:00"])
                .stdin(std::fs::File::open(case_file("events.json"))?)
                .output()?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, format!("{value}\n").as_bytes());
        }
    }
    Ok(())
}

#[test]
fn conformance_command_executes_complete_corpus() {
    let output = match Command::new(env!("CARGO_BIN_EXE_fare"))
        .args(["conformance", "run"])
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("fare conformance failed: {error}"),
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!(
            "conformance: {} cases passed\n",
            fare_solver_conformance::embedded_cases().len()
        )
    );
}
