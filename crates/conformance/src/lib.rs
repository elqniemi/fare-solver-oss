//! Conformance corpus loading and native runner support for all `CF-*` families.

#![forbid(unsafe_code)]

mod loader;
pub use loader::{load_case, load_corpus, CaseManifest, LoadError, LoadedCase};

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
}

/// Return embedded conformance inputs in deterministic corpus order.
#[must_use]
pub fn embedded_cases() -> &'static [EmbeddedCase] {
    generated_vectors::CASES
}

/// Return the linked engine version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[cfg(test)]
mod tests {
    use super::{embedded_cases, load_corpus, loader::resolve_submitted_events};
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
            .map(super::LoadedCase::identity)
            .collect::<Vec<_>>();
        let mut sorted = identities.clone();
        sorted.sort();
        assert_eq!(identities, sorted, "corpus order must be byte-stable");
        assert_eq!(
            identities.len(),
            identities.iter().collect::<BTreeSet<_>>().len()
        );
        assert!(cases.iter().all(|case| !case.compiled_ir.is_empty()));
        assert_eq!(embedded_cases().len(), cases.len());
        for (case, embedded) in cases.iter().zip(embedded_cases()) {
            assert_eq!(embedded.identity, case.identity());
            assert_eq!(embedded.evaluation_time, case.manifest.evaluation_at);
            assert_eq!(embedded.policy_json, serde_json::to_vec(&case.policy)?);
            assert_eq!(
                embedded.events_json,
                serde_json::to_vec(&case.submitted_events)?
            );
            assert_eq!(embedded.compiled_ir, case.compiled_ir);
        }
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
        assert!(resolve_submitted_events(&events, Some(&[])).is_err());
        assert!(resolve_submitted_events(&[], None).is_err());
        assert!(resolve_submitted_events(&[events[0].clone(), events[0].clone()], None).is_err());
    }
}
