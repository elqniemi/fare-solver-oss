//! Command-line boundary for fare-solver compilation, solving, explanation, and conformance.

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use policy_core::{compile, SourceFormat};

const USAGE: &str =
    "usage: fare policy compile <policy.json|policy.yaml> --out <policy.fsir> [--format json|yaml]";

fn main() -> ExitCode {
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}

fn run(arguments: &[OsString]) -> Result<(), u8> {
    if arguments.is_empty() {
        println!("fare {}", fare_solver_engine::engine_version());
        return Ok(());
    }
    if arguments.first().and_then(|value| value.to_str()) != Some("policy")
        || arguments.get(1).and_then(|value| value.to_str()) != Some("compile")
    {
        eprintln!("{USAGE}");
        return Err(2);
    }
    let Some(source) = arguments.get(2).map(PathBuf::from) else {
        eprintln!("{USAGE}");
        return Err(2);
    };
    let mut output = None;
    let mut explicit_format = None;
    let mut index = 3_usize;
    while index < arguments.len() {
        match arguments[index].to_str() {
            Some("--out" | "-o") => {
                let Some(value) = arguments.get(index + 1) else {
                    eprintln!("{USAGE}");
                    return Err(2);
                };
                output = Some(PathBuf::from(value));
                index += 2;
            }
            Some("--format") => {
                let Some(value) = arguments.get(index + 1).and_then(|value| value.to_str()) else {
                    eprintln!("{USAGE}");
                    return Err(2);
                };
                explicit_format = match value {
                    "json" => Some(SourceFormat::Json),
                    "yaml" => Some(SourceFormat::Yaml),
                    _ => {
                        eprintln!("{USAGE}");
                        return Err(2);
                    }
                };
                index += 2;
            }
            _ => {
                eprintln!("{USAGE}");
                return Err(2);
            }
        }
    }
    let Some(output) = output else {
        eprintln!("{USAGE}");
        return Err(2);
    };
    let format = explicit_format.or_else(|| infer_format(&source));
    let Some(format) = format else {
        eprintln!("cannot infer policy format; pass --format json|yaml");
        return Err(2);
    };
    let source_bytes = match fs::read(&source) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("cannot read policy {}: {error}", source.display());
            return Err(1);
        }
    };
    let policy = match compile(&source_bytes, format) {
        Ok(policy) => policy,
        Err(error) => {
            match error.to_json() {
                Ok(json) => eprintln!("{json}"),
                Err(_) => eprintln!("policy compilation failed"),
            }
            return Err(2);
        }
    };
    if let Err(error) = fs::write(&output, policy.ir()) {
        eprintln!("cannot write IR {}: {error}", output.display());
        return Err(1);
    }
    match policy.metadata_json() {
        Ok(metadata) => println!("{metadata}"),
        Err(error) => {
            eprintln!("cannot serialize compile metadata: {error}");
            return Err(1);
        }
    }
    Ok(())
}

fn infer_format(path: &Path) -> Option<SourceFormat> {
    match path.extension().and_then(|value| value.to_str()) {
        Some("json") => Some(SourceFormat::Json),
        Some("yaml" | "yml") => Some(SourceFormat::Yaml),
        _ => None,
    }
}
