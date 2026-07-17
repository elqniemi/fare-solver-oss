//! Native host for the temporary fixture-backed conformance evaluator.

#![forbid(unsafe_code)]

use fare_solver_conformance::fixture_backed_stub_cases;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

fn output_name(identity: &str) -> String {
    format!("{}.decision.jcs.json", identity.replace('/', "__"))
}

fn require_empty_directory(path: &Path) -> Result<(), Box<dyn Error>> {
    if path.exists() && fs::read_dir(path)?.next().is_some() {
        return Err(format!("output directory is not empty: {}", path.display()).into());
    }
    fs::create_dir_all(path)?;
    Ok(())
}

fn output_directory() -> Result<PathBuf, Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let directory = arguments
        .next()
        .ok_or("usage: conformance-native <empty-output-directory>")?;
    if arguments.next().is_some() {
        return Err("usage: conformance-native <empty-output-directory>".into());
    }
    if directory == OsString::new() {
        return Err("output directory cannot be empty".into());
    }
    Ok(PathBuf::from(directory))
}

fn main() -> Result<(), Box<dyn Error>> {
    let directory = output_directory()?;
    require_empty_directory(&directory)?;
    for case in fixture_backed_stub_cases() {
        fs::write(
            directory.join(output_name(case.identity)),
            case.expected_decision,
        )?;
    }
    println!(
        "native fixture-backed stub emitted {} cases",
        fixture_backed_stub_cases().len()
    );
    Ok(())
}
