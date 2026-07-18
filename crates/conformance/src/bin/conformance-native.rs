//! Native host for exact conformance evaluation through the public engine API.

#![forbid(unsafe_code)]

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
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cases = fare_solver_conformance::load_corpus(&repository.join("conformance"))?;
    for case in &cases {
        let identity = format!("{}/{}", case.manifest.family, case.manifest.case_name);
        let events_json = serde_json::to_vec(&case.submitted_events)?;
        let decision = fare_solver_engine::solve_authored_json(
            &serde_json::to_vec(&case.policy)?,
            &case.compiled_ir,
            &events_json,
            &case.manifest.evaluation_at,
        )?;
        fs::write(directory.join(output_name(&identity)), decision)?;
    }
    println!("native engine evaluated {} cases", cases.len());
    Ok(())
}
