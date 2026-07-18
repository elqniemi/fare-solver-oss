//! Command-line boundary for fare-solver compilation, solving, explanation, and conformance.

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use fare_solver_conformance::load_corpus;
use policy_core::{compile, SourceFormat};
use serde_json::Value;

struct Options {
    format: Option<SourceFormat>,
    output: Option<PathBuf>,
    at: Option<String>,
}

const USAGE: &str = "fare 0.1.0\n\
\n\
USAGE:\n\
  fare policy compile <policy.json|policy.yaml> --out <policy.fsir> [--format json|yaml]\n\
  fare policy digest <policy.json|policy.yaml> [--format json|yaml]\n\
  fare solve <policy.json|policy.yaml> <events.json> --at <RFC3339> [--format json|yaml]\n\
  fare explain <policy.json|policy.yaml> <events.json> --at <RFC3339> [--format json|yaml]\n\
  fare conformance run [<corpus-directory>]\n\
  fare --help";

fn main() -> ExitCode {
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}

fn run(arguments: &[OsString]) -> Result<(), u8> {
    let words = arguments
        .iter()
        .map(|value| value.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| usage_error("arguments must be UTF-8"))?;
    match words.as_slice() {
        [] => {
            println!("fare {}", fare_solver_engine::engine_version());
            Ok(())
        }
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["policy", "compile", source, rest @ ..] => policy_compile(source, rest),
        ["policy", "digest", source, rest @ ..] => policy_digest(source, rest),
        ["solve", policy, events, rest @ ..] => solve(policy, events, rest, false),
        ["explain", policy, events, rest @ ..] => solve(policy, events, rest, true),
        ["conformance", "run"] => conformance_run(None),
        ["conformance", "run", root] => conformance_run(Some(root)),
        _ => Err(usage_error("unknown or incomplete command")),
    }
}

fn policy_compile(source: &str, arguments: &[&str]) -> Result<(), u8> {
    let options = options(arguments)?;
    if options.at.is_some() {
        return Err(usage_error("--at is not valid for policy compile"));
    }
    let output = options
        .output
        .ok_or_else(|| usage_error("policy compile requires --out"))?;
    let source = Path::new(source);
    let compiled = compile_file(source, options.format)?;
    fs::write(&output, compiled.ir())
        .map_err(|error| io_error(&format!("cannot write IR {}: {error}", output.display())))?;
    println!(
        "{}",
        compiled
            .metadata_json()
            .map_err(|error| internal_json(&error))?
    );
    Ok(())
}

fn policy_digest(source: &str, arguments: &[&str]) -> Result<(), u8> {
    let options = options(arguments)?;
    if options.output.is_some() || options.at.is_some() {
        return Err(usage_error("policy digest accepts only --format"));
    }
    let compiled = compile_file(Path::new(source), options.format)?;
    println!(
        "{}",
        compiled
            .metadata_json()
            .map_err(|error| internal_json(&error))?
    );
    Ok(())
}

fn solve(policy: &str, events: &str, arguments: &[&str], explain_only: bool) -> Result<(), u8> {
    let options = options(arguments)?;
    if options.output.is_some() {
        return Err(usage_error(
            "solve and explain write canonical JSON to stdout",
        ));
    }
    let at = options
        .at
        .ok_or_else(|| usage_error("solve and explain require explicit --at"))?;
    let compiled = compile_file(Path::new(policy), options.format)?;
    let events = read(Path::new(events), "events")?;
    let decision = fare_solver_engine::solve_json(&compiled, &events, &at)
        .map_err(|error| engine_error(&error))?;
    if explain_only {
        let value: Value =
            serde_json::from_slice(&decision).map_err(|error| internal_json(&error))?;
        println!(
            "{}",
            serde_json::to_string(&value["explanation"]).map_err(|error| internal_json(&error))?
        );
    } else {
        println!(
            "{}",
            String::from_utf8(decision).map_err(|error| io_error(&error.to_string()))?
        );
    }
    Ok(())
}

fn conformance_run(root: Option<&str>) -> Result<(), u8> {
    let root = root.map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance"),
        PathBuf::from,
    );
    let cases = load_corpus(&root).map_err(|error| io_error(&error.to_string()))?;
    for case in &cases {
        let policy = serde_json::to_vec(&case.policy).map_err(|error| internal_json(&error))?;
        let events =
            serde_json::to_vec(&case.submitted_events).map_err(|error| internal_json(&error))?;
        let decision = fare_solver_engine::solve_authored_json(
            &policy,
            &case.compiled_ir,
            &events,
            &case.manifest.evaluation_at,
        )
        .map_err(|error| engine_error(&error))?;
        let expected =
            serde_json::to_vec(&case.expected_decision).map_err(|error| internal_json(&error))?;
        if decision != expected {
            eprintln!(
                "conformance mismatch: {}/{}",
                case.manifest.family, case.manifest.case_name
            );
            return Err(1);
        }
    }
    println!("conformance: {} cases passed", cases.len());
    Ok(())
}

fn options(arguments: &[&str]) -> Result<Options, u8> {
    let mut format = None;
    let mut output = None;
    let mut at = None;
    let mut index = 0;
    while index < arguments.len() {
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| usage_error("option value is missing"))?;
        match arguments[index] {
            "--format" => format = Some(parse_format(value)?),
            "--out" | "-o" => output = Some(PathBuf::from(value)),
            "--at" => at = Some((*value).to_owned()),
            _ => return Err(usage_error("unknown option")),
        }
        index += 2;
    }
    Ok(Options { format, output, at })
}

fn compile_file(
    path: &Path,
    format: Option<SourceFormat>,
) -> Result<policy_core::CompiledPolicy, u8> {
    let format = format
        .or_else(|| infer_format(path))
        .ok_or_else(|| usage_error("cannot infer policy format; pass --format json|yaml"))?;
    let bytes = read(path, "policy")?;
    compile(&bytes, format).map_err(|error| {
        eprintln!("{}", error.to_json().unwrap_or_else(|_| error.to_string()));
        2
    })
}

fn read(path: &Path, label: &str) -> Result<Vec<u8>, u8> {
    fs::read(path)
        .map_err(|error| io_error(&format!("cannot read {label} {}: {error}", path.display())))
}

fn parse_format(value: &str) -> Result<SourceFormat, u8> {
    match value {
        "json" => Ok(SourceFormat::Json),
        "yaml" => Ok(SourceFormat::Yaml),
        _ => Err(usage_error("format must be json or yaml")),
    }
}

fn infer_format(path: &Path) -> Option<SourceFormat> {
    match path.extension().and_then(|value| value.to_str()) {
        Some("json") => Some(SourceFormat::Json),
        Some("yaml" | "yml") => Some(SourceFormat::Yaml),
        _ => None,
    }
}

fn engine_error(error: &fare_solver_engine::EngineError) -> u8 {
    eprintln!(
        "{{\"error\":{:?},\"message\":{:?}}}",
        error.code(),
        error.message()
    );
    2
}

fn internal_json(error: &serde_json::Error) -> u8 {
    io_error(&format!("JSON serialization failed: {error}"))
}

fn usage_error(message: &str) -> u8 {
    eprintln!("{message}\n{USAGE}");
    2
}

fn io_error(message: &str) -> u8 {
    eprintln!("{message}");
    1
}
