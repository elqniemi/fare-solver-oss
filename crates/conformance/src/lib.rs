//! Conformance corpus loading and native runner support for all `CF-*` families.

#![forbid(unsafe_code)]

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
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

/// One complete trusted input embedded for the no-filesystem Wasm conformance host.
#[derive(Debug, PartialEq, Eq)]
pub struct EmbeddedCase {
    /// Stable `<family>/<case>` identity.
    pub identity: &'static str,
    /// Canonical authored policy JSON.
    pub policy_json: &'static [u8],
    /// Independently fixed compiled IR input.
    pub compiled_ir: &'static [u8],
    /// Canonical submitted-event array, including declared duplicates.
    pub events_json: &'static [u8],
    /// Explicit evaluation instant.
    pub evaluation_time: &'static str,
}

mod generated_vectors {
    use super::EmbeddedCase;

    include!(concat!(env!("OUT_DIR"), "/embedded_vectors.rs"));

    pub(super) fn cases() -> &'static [EmbeddedCase] {
        CASES
    }
}

/// Return embedded conformance inputs in deterministic corpus order.
#[must_use]
pub fn embedded_cases() -> &'static [EmbeddedCase] {
    generated_vectors::cases()
}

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

fn resolve_submitted_events(
    events: &[Value],
    submission_order: Option<&[String]>,
) -> Result<Vec<Value>, LoadError> {
    let mut by_id = BTreeMap::new();
    let mut canonical_order = Vec::with_capacity(events.len());
    for event in events {
        let event_id = event
            .get("event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| LoadError::Layout("event is missing a string event_id".to_owned()))?;
        if by_id.insert(event_id, event).is_some() {
            return Err(LoadError::Layout(format!(
                "duplicate accepted event ID: {event_id}"
            )));
        }
        canonical_order.push(event_id.to_owned());
    }
    let order = submission_order.unwrap_or(&canonical_order);
    if order.is_empty() {
        return Err(LoadError::Layout(
            "submission order must not be empty".to_owned(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut submitted = Vec::with_capacity(order.len());
    for event_id in order {
        let event = by_id.get(event_id.as_str()).ok_or_else(|| {
            LoadError::Layout(format!("submission order names unknown event: {event_id}"))
        })?;
        seen.insert(event_id.as_str());
        submitted.push((*event).clone());
    }
    if seen.len() != by_id.len() {
        return Err(LoadError::Layout(
            "submission order omits an accepted event".to_owned(),
        ));
    }
    Ok(submitted)
}

fn directory_entries(path: &Path) -> Result<Vec<fs::DirEntry>, LoadError> {
    let entries = fs::read_dir(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut collected = entries
        .map(|entry| {
            entry.map_err(|source| LoadError::Io {
                path: path.to_path_buf(),
                source,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    collected.sort_by_key(fs::DirEntry::file_name);
    Ok(collected)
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
    let actual_files = entries
        .iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<BTreeSet<_>>();
    let expected_files = CASE_FILES
        .iter()
        .map(|name| (*name).to_owned())
        .collect::<BTreeSet<_>>();
    if actual_files != expected_files {
        return Err(LoadError::Layout(format!(
            "{}: case files differ from v1 layout",
            directory.display()
        )));
    }
    for entry in &entries {
        let file_type = entry.file_type().map_err(|source| LoadError::Io {
            path: entry.path(),
            source,
        })?;
        if !file_type.is_file() || file_type.is_symlink() {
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
        let family_type = family_entry.file_type().map_err(|source| LoadError::Io {
            path: family_entry.path(),
            source,
        })?;
        if !family_type.is_dir() || family_type.is_symlink() {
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
            let case_type = case_entry.file_type().map_err(|source| LoadError::Io {
                path: case_entry.path(),
                source,
            })?;
            if !case_type.is_dir() || case_type.is_symlink() {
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

/// Return the linked engine version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[cfg(test)]
mod tests {
    use super::{embedded_cases, load_corpus, resolve_submitted_events};
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::error::Error;
    use std::path::Path;

    #[test]
    fn loader_and_embedded_inputs_match_hand_authored_vectors() -> Result<(), Box<dyn Error>> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
        let cases = load_corpus(&root)?;
        let identities = cases
            .iter()
            .map(|case| format!("{}/{}", case.manifest.family, case.manifest.case_name))
            .collect::<Vec<_>>();
        let mut sorted = identities.clone();
        sorted.sort();
        assert_eq!(identities, sorted, "corpus order must be byte-stable");
        assert_eq!(
            identities.len(),
            identities.iter().collect::<BTreeSet<_>>().len()
        );
        assert!(cases.iter().all(|case| !case.compiled_ir.is_empty()));
        let embedded_identities = embedded_cases()
            .iter()
            .map(|case| case.identity)
            .collect::<Vec<_>>();
        assert_eq!(embedded_identities, identities);
        let duplicate = cases
            .iter()
            .find(|case| case.manifest.case_name == "identical-duplicate-dedup")
            .ok_or("duplicate replay case is missing")?;
        assert_eq!(duplicate.events.len(), 1);
        assert_eq!(duplicate.submitted_events.len(), 2);
        assert_eq!(duplicate.submitted_events[0], duplicate.submitted_events[1]);
        let late = cases
            .iter()
            .find(|case| case.manifest.case_name == "late-event-canonical-order")
            .ok_or("late replay case is missing")?;
        assert_eq!(
            late.submitted_events[0]["event_id"],
            "evt_cf_edge_replay_late_event_canonical_order_2"
        );
        assert_eq!(
            late.submitted_events[1]["event_id"],
            "evt_cf_edge_replay_late_event_canonical_order_1"
        );
        Ok(())
    }

    #[test]
    fn submission_order_rejects_unknown_and_missing_events() {
        let events = vec![json!({"event_id": "evt_a"}), json!({"event_id": "evt_b"})];
        assert!(
            resolve_submitted_events(&events, Some(&["evt_b".to_owned(), "evt_a".to_owned()]))
                .is_ok()
        );
        assert!(resolve_submitted_events(
            &events[..1],
            Some(&["evt_a".to_owned(), "evt_a".to_owned()])
        )
        .is_ok());
        assert!(resolve_submitted_events(&events, Some(&["evt_a".to_owned()])).is_err());
        assert!(resolve_submitted_events(&events, Some(&["evt_unknown".to_owned()])).is_err());
    }
}
