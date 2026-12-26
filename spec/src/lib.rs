//! Compile-only smoke target for generated fare-solver protobuf bindings.

#![forbid(unsafe_code)]

/// Generated protobuf packages rooted at `fare_solver`.
#[allow(
    missing_docs,
    clippy::doc_markdown,
    clippy::large_enum_variant,
    clippy::must_use_candidate
)]
pub mod fare_solver {
    /// Version 1 public fare-domain contract.
    pub mod v1 {
        include!(concat!(env!("OUT_DIR"), "/fare_solver.v1.rs"));
    }

    /// Agent interoperability packages.
    pub mod agent {
        /// Version 1 Fare Agent Interop Profile contract.
        pub mod v1 {
            include!(concat!(env!("OUT_DIR"), "/fare_solver.agent.v1.rs"));
        }
    }
}

/// Backward-compatible shorthand for the version 1 fare-domain package.
pub use fare_solver::v1;

/// Shorthand for the version 1 agent interoperability package.
pub use fare_solver::agent::v1 as agent_v1;

#[cfg(test)]
mod tests {
    use super::v1::{
        fare_event, solve_response, CompiledPolicyInput, CoverageStatus, Decision,
        DecisionMoneyAmount, EngineError, EventSource, EventType, FareErrorCode, FareEvent,
        Finality, LedgerEntry, LedgerEntryType, SolveRequest, SolveResponse, SolverProfile,
        TapInData,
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

    #[test]
    fn generated_engine_boundary_types_and_error_numbers_are_usable() {
        let request = SolveRequest {
            schema_version: "1".to_owned(),
            request_id: "request_test_codegen".to_owned(),
            abi_major: 1,
            policy: Some(CompiledPolicyInput {
                compiled_ir: vec![0x01],
                authored_policy_digest: "sha256:test-authored".to_owned(),
                compiled_ir_digest: "sha256:test-compiled".to_owned(),
                policy_schema_version: "1.0".to_owned(),
                tzdb_version: "2026a".to_owned(),
            }),
            evaluation_time: "2026-03-10T08:15:00Z".to_owned(),
            profile: SolverProfile::RealTime.into(),
            ..SolveRequest::default()
        };
        let response = SolveResponse {
            schema_version: "1".to_owned(),
            request_id: request.request_id.clone(),
            outcome: Some(solve_response::Outcome::Error(EngineError {
                code: FareErrorCode::OutOfProfile.into(),
                message: "certified profile exceeded".to_owned(),
                issues: Vec::new(),
            })),
        };

        assert_eq!(request.profile(), SolverProfile::RealTime);
        assert_eq!(response.request_id, "request_test_codegen");
        assert_eq!(FareErrorCode::InvalidArgument as i32, 1);
        assert_eq!(FareErrorCode::Internal as i32, 15);
    }
}
