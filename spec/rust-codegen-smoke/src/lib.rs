//! Compile-only smoke target for generated fare-solver protobuf bindings.

#![forbid(unsafe_code)]

/// Version 1 public contract generated from `spec/proto`.
#[allow(missing_docs, clippy::doc_markdown, clippy::must_use_candidate)]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/fare_solver.v1.rs"));
}

#[cfg(test)]
mod tests {
    use super::v1::{
        fare_event, CoverageStatus, Decision, DecisionMoneyAmount, EventSource, EventType,
        FareEvent, Finality, LedgerEntry, LedgerEntryType, SolverProfile, TapInData,
    };

    #[test]
    fn generated_event_types_are_usable() {
        let event = FareEvent {
            schema_version: "1".to_owned(),
            event_id: "evt_test_codegen".to_owned(),
            account_ref: "acct_test_codegen".to_owned(),
            event_type: EventType::TapIn.into(),
            occurred_at: "2026-03-10T08:15:00Z".to_owned(),
            source: Some(EventSource {
                source_id: "source_test_codegen".to_owned(),
                source_sequence: 1,
            }),
            detail: Some(fare_event::Detail::TapIn(TapInData {
                validator_ref: None,
            })),
            ..FareEvent::default()
        };

        assert_eq!(event.event_type(), EventType::TapIn);
    }

    #[test]
    fn generated_decision_and_ledger_types_are_usable() {
        let decision = Decision {
            schema_version: "1".to_owned(),
            decision_id: "decision_test_codegen".to_owned(),
            coverage_status: CoverageStatus::Covered.into(),
            finality: Finality::Provisional.into(),
            solver_profile: SolverProfile::RealTime.into(),
            ledger_delta: vec![LedgerEntry {
                entry_id: "entry_test_codegen".to_owned(),
                r#type: LedgerEntryType::Debit.into(),
                amount: Some(DecisionMoneyAmount {
                    minor_units: 300,
                    currency: "EUR".to_owned(),
                }),
                ..LedgerEntry::default()
            }],
            ..Decision::default()
        };

        assert_eq!(decision.coverage_status(), CoverageStatus::Covered);
        assert_eq!(decision.ledger_delta[0].r#type(), LedgerEntryType::Debit);
    }
}
