//! Closed conformance layout shared by the native loader and the Wasm build.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

const CASE_FILES: [&str; 5] = [
    "case.json",
    "compiled-ir.bin",
    "events.json",
    "expected-decision.json",
    "policy.json",
];

/// Closed v1 metadata from a conformance case's `case.json`.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CaseManifest {
    /// Vector format major version.
    pub format_version: String,
    /// `CF-*` family directory name.
    pub family: String,
    /// Case directory name.
    #[serde(rename = "case")]
    pub case_name: String,
    /// Normative taxonomy IDs exercised by the case.
    pub taxonomy_ids: Vec<String>,
    /// Human-readable case intent.
    pub description: String,
    /// Optional event-ID ingestion sequence, including idempotent duplicate submissions.
    pub submission_order: Option<Vec<String>>,
    /// Explicit evaluation instant supplied to the engine.
    pub evaluation_at: String,
    /// SHA-256 of the canonical hand-authored expected Decision bytes.
    pub expected_decision_digest: String,
}

/// Parse-only representation of one v1 vector.
#[derive(Debug)]
pub struct LoadedCase {
    /// Case directory.
    pub directory: PathBuf,
    /// Closed case metadata.
    pub manifest: CaseManifest,
    /// Authored policy JSON value.
    pub policy: Value,
    /// Canonical fare-event JSON values.
    pub events: Vec<Value>,
    /// Exact fare-event values resolved in declared ingestion order, including duplicates.
    pub submitted_events: Vec<Value>,
    /// Exact independently fixed compiled-IR input bytes.
    pub compiled_ir: Vec<u8>,
    /// Hand-authored expected Decision JSON value.
    pub expected_decision: Value,
}

impl LoadedCase {
    /// Stable family/case identity.
    #[must_use]
    pub fn identity(&self) -> String {
        format!("{}/{}", self.manifest.family, self.manifest.case_name)
    }
}

/// Loud vector loading failure; malformed cases are never skipped.
#[derive(Debug)]
pub enum LoadError {
    /// File-system read failure.
    Io {
        /// Path being read.
        path: PathBuf,
        /// Underlying failure.
        source: std::io::Error,
    },
    /// Strict JSON parse failure.
    Json {
        /// JSON path being parsed.
        path: PathBuf,
        /// Underlying failure.
        source: serde_json::Error,
    },
    /// Invalid directory or manifest structure.
    Layout(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(formatter, "{}: {source}", path.display()),
            Self::Json { path, source } => write!(formatter, "{}: {source}", path.display()),
            Self::Layout(message) => formatter.write_str(message),
        }
    }
}

impl Error for LoadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            Self::Layout(_) => None,
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, LoadError> {
    fs::read(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let bytes = read(path)?;
    serde_json::from_slice(&bytes).map_err(|source| LoadError::Json {
        path: path.to_path_buf(),
        source,
    })
}

pub(super) fn resolve_submitted_events(
    events: &[Value],
    submission_order: Option<&[String]>,
) -> Result<Vec<Value>, LoadError> {
    let mut by_id = BTreeMap::new();
    for event in events {
        let id = event
            .get("event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| LoadError::Layout("event is missing a string event_id".to_owned()))?;
        if by_id.insert(id, (event, false)).is_some() {
            return Err(LoadError::Layout(format!(
                "duplicate accepted event ID: {id}"
            )));
        }
    }
    if submission_order.map_or(events.is_empty(), <[String]>::is_empty) {
        return Err(LoadError::Layout(
            "submission order must not be empty".to_owned(),
        ));
    }
    let Some(order) = submission_order else {
        return Ok(events.to_vec());
    };
    let mut submitted = Vec::with_capacity(order.len());
    for id in order {
        let (event, seen) = by_id.get_mut(id.as_str()).ok_or_else(|| {
            LoadError::Layout(format!("submission order names unknown event: {id}"))
        })?;
        *seen = true;
        submitted.push((*event).clone());
    }
    if by_id.values().any(|(_, seen)| !seen) {
        return Err(LoadError::Layout(
            "submission order omits an accepted event".to_owned(),
        ));
    }
    Ok(submitted)
}

fn directory_entries(path: &Path) -> Result<Vec<fs::DirEntry>, LoadError> {
    let failed = |source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut entries = fs::read_dir(path)
        .map_err(failed)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

fn file_type(entry: &fs::DirEntry) -> Result<fs::FileType, LoadError> {
    entry.file_type().map_err(|source| LoadError::Io {
        path: entry.path(),
        source,
    })
}

fn utf8_name(path: &Path) -> Result<&str, LoadError> {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| LoadError::Layout(format!("{}: non-UTF-8 path", path.display())))
}

/// Load one case without invoking the engine or deriving expected output.
///
/// # Errors
///
/// Returns [`LoadError`] when the closed v1 layout, manifest, or JSON input is invalid.
pub fn load_case(directory: &Path) -> Result<LoadedCase, LoadError> {
    let entries = directory_entries(directory)?;
    if entries.iter().map(fs::DirEntry::file_name).ne(CASE_FILES) {
        return Err(LoadError::Layout(format!(
            "{}: case files differ from v1 layout",
            directory.display()
        )));
    }
    for entry in &entries {
        if !file_type(entry)?.is_file() {
            return Err(LoadError::Layout(format!(
                "{}: case entries must be regular files",
                entry.path().display()
            )));
        }
    }

    let manifest: CaseManifest = read_json(&directory.join("case.json"))?;
    let case_name = utf8_name(directory)?;
    let family_directory = directory
        .parent()
        .ok_or_else(|| LoadError::Layout(format!("{}: case has no family", directory.display())))?;
    let family_name = utf8_name(family_directory)?;
    if manifest.format_version != "1"
        || manifest.case_name != case_name
        || manifest.family != family_name
    {
        return Err(LoadError::Layout(format!(
            "{}: manifest identity or format version mismatch",
            directory.display()
        )));
    }
    if manifest.taxonomy_ids.is_empty()
        || !manifest
            .taxonomy_ids
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    {
        return Err(LoadError::Layout(format!(
            "{}: taxonomy IDs must be nonempty, unique, and sorted",
            directory.display()
        )));
    }
    if !manifest.expected_decision_digest.starts_with("sha256:")
        || manifest.expected_decision_digest.len() != 71
    {
        return Err(LoadError::Layout(format!(
            "{}: malformed expected Decision digest",
            directory.display()
        )));
    }

    let policy = read_json(&directory.join("policy.json"))?;
    let events: Vec<Value> = read_json(&directory.join("events.json"))?;
    let submitted_events = resolve_submitted_events(&events, manifest.submission_order.as_deref())?;
    let compiled_ir = read(&directory.join("compiled-ir.bin"))?;
    let expected_decision = read_json(&directory.join("expected-decision.json"))?;

    Ok(LoadedCase {
        directory: directory.to_path_buf(),
        manifest,
        policy,
        events,
        submitted_events,
        compiled_ir,
        expected_decision,
    })
}

/// Load the complete `CF-*` corpus in deterministic family/case byte order.
///
/// # Errors
///
/// The separately validated `agent/` protocol corpus is not an engine-vector family. Returns
/// [`LoadError`] on the first malformed `CF-*` family or case; invalid engine cases are never
/// skipped.
pub fn load_corpus(root: &Path) -> Result<Vec<LoadedCase>, LoadError> {
    let mut cases = Vec::new();
    for family_entry in directory_entries(root)? {
        if !file_type(&family_entry)?.is_dir() {
            return Err(LoadError::Layout(format!(
                "{}: corpus entries must be family directories",
                family_entry.path().display()
            )));
        }
        let family_path = family_entry.path();
        let family_name = utf8_name(&family_path)?;
        if family_name == "agent" {
            continue;
        }
        if !family_name.starts_with("CF-") {
            return Err(LoadError::Layout(format!(
                "{}: invalid family name",
                family_path.display()
            )));
        }
        let derivation = read(&family_path.join("DERIVATION.md"))?;
        if derivation.iter().all(u8::is_ascii_whitespace) {
            return Err(LoadError::Layout(format!(
                "{}: empty DERIVATION.md",
                family_path.display()
            )));
        }
        for case_entry in directory_entries(&family_path)? {
            if case_entry.file_name() == "DERIVATION.md" {
                continue;
            }
            if !file_type(&case_entry)?.is_dir() {
                return Err(LoadError::Layout(format!(
                    "{}: family entries must be case directories",
                    case_entry.path().display()
                )));
            }
            cases.push(load_case(&case_entry.path())?);
        }
    }
    Ok(cases)
}
