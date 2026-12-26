use std::error::Error;
use std::fmt::{self, Display, Formatter};

use crate::decision::{self, EntryKind};
use crate::events::Input;
use crate::m1::{decode_ir, validate_time, IrPolicy};
use crate::EngineError;
use fare_solver_proto_smoke::v1::{
    self, fare_event, solve_response, CompiledPolicyInput, CoverageStatus, Decision,
    DecisionEntitlement, DecisionMoneyAmount, EngineError as ProtoEngineError, EventType,
    ExplanationGraph, ExplanationNode, FareErrorCode, FareEvent, Finality, LedgerEntry,
    LedgerEntryType, PeriodTotal, PlanStep, SettlementInstruction, SolveRequest, SolveResponse,
    SolverProfile,
};
use policy_core::{digest_bytes, valid_digest};
use prost::encoding::{decode_key, DecodeContext, WireType};
use prost::Message;

/// Supported engine-boundary ABI major.
pub const ABI_MAJOR: u32 = 1;
/// Supported engine-boundary ABI minor.
pub const ABI_MINOR: u32 = 0;

/// Failure to decode a request or serialize the boundary response itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BoundaryError {
    /// Input bytes are not one valid, unambiguous `SolveRequest` message.
    InvalidProtobuf(String),
    /// A complete response could not be serialized.
    Serialization(String),
}

impl BoundaryError {
    /// Stable boundary error category.
    #[must_use]
    pub const fn code(&self) -> FareErrorCode {
        match self {
            Self::InvalidProtobuf(_) => FareErrorCode::InvalidProtobuf,
            Self::Serialization(_) => FareErrorCode::Internal,
        }
    }
}

impl Display for BoundaryError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidProtobuf(message) | Self::Serialization(message) => {
                formatter.write_str(message)
            }
        }
    }
}

impl Error for BoundaryError {}

#[derive(Clone, Debug)]
struct ResponseError {
    code: FareErrorCode,
    message: String,
}

impl ResponseError {
    fn new(code: FareErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Execute one pure protobuf engine request and return canonical protobuf response bytes.
///
/// Decodable request failures are encoded as typed `SolveResponse.error` outcomes so they cannot
/// carry a partial decision. Only malformed protobuf input or response serialization failure is
/// returned as [`BoundaryError`].
///
/// # Errors
///
/// Returns [`BoundaryError::InvalidProtobuf`] for malformed or ambiguous wire bytes and
/// [`BoundaryError::Serialization`] if the complete response cannot be encoded.
pub fn solve(request_bytes: &[u8]) -> Result<Vec<u8>, BoundaryError> {
    let request = decode_request(request_bytes)?;
    let outcome = match execute_request(&request) {
        Ok(decision) => solve_response::Outcome::Decision(decision),
        Err(error) => solve_response::Outcome::Error(ProtoEngineError {
            code: error.code.into(),
            message: error.message,
            issues: Vec::new(),
        }),
    };
    let response = SolveResponse {
        schema_version: "1".to_owned(),
        request_id: request.request_id,
        outcome: Some(outcome),
    };
    Ok(response.encode_to_vec())
}

fn execute_request(request: &SolveRequest) -> Result<Decision, ResponseError> {
    if request.schema_version != "1" {
        return Err(ResponseError::new(
            FareErrorCode::UnsupportedSchemaVersion,
            "SolveRequest schema_version must be 1",
        ));
    }
    if request.request_id.is_empty() {
        return Err(ResponseError::new(
            FareErrorCode::InvalidArgument,
            "request_id must not be empty",
        ));
    }
    if request.abi_major != ABI_MAJOR || request.abi_minor > ABI_MINOR {
        return Err(ResponseError::new(
            FareErrorCode::UnsupportedAbiVersion,
            "requested ABI version is unsupported",
        ));
    }
    if SolverProfile::try_from(request.profile).ok() != Some(SolverProfile::RealTime) {
        return Err(ResponseError::new(
            FareErrorCode::OutOfProfile,
            "M1 boundary requires the real-time solver profile",
        ));
    }
    if request
        .previous_snapshot
        .as_deref()
        .is_some_and(|bytes| bytes != [0])
    {
        return Err(ResponseError::new(
            FareErrorCode::SnapshotInvalid,
            "M1 snapshot must be the version-1 zero snapshot",
        ));
    }
    if !request.price_epochs.is_empty() {
        return Err(ResponseError::new(
            FareErrorCode::OutOfProfile,
            "price epochs are outside the M1 execution profile",
        ));
    }

    let policy = request.policy.as_ref().ok_or_else(|| {
        ResponseError::new(
            FareErrorCode::InvalidArgument,
            "compiled policy is required",
        )
    })?;
    validate_policy_identity(policy)?;
    let ir = decode_ir(&policy.compiled_ir);
    validate_header(policy, ir.as_ref().ok())?;
    request.events.iter().try_for_each(validate_event)?;
    validate_time(&request.evaluation_time).map_err(|error| engine_response_error(&error))?;
    let ir = ir.map_err(|error| engine_response_error(&error))?;
    ir.check_digest(&policy.authored_policy_digest)
        .map_err(|error| engine_response_error(&error))?;
    let decision = ir
        .solve_inputs(
            request.events.iter().map(Input::Protobuf),
            &policy.compiled_ir_digest,
        )
        .map_err(|error| engine_response_error(&error))?;
    project_decision(decision)
}

fn validate_policy_identity(policy: &CompiledPolicyInput) -> Result<(), ResponseError> {
    if policy.policy_schema_version != "1.0" {
        return Err(ResponseError::new(
            FareErrorCode::UnsupportedSchemaVersion,
            "policy_schema_version must be 1.0",
        ));
    }
    if !valid_digest(&policy.authored_policy_digest) {
        return Err(ResponseError::new(
            FareErrorCode::PolicyDigestMismatch,
            "authored_policy_digest is malformed",
        ));
    }
    if digest_bytes(&policy.compiled_ir) != policy.compiled_ir_digest {
        return Err(ResponseError::new(
            FareErrorCode::PolicyDigestMismatch,
            "compiled IR does not match compiled_ir_digest",
        ));
    }
    Ok(())
}

// The ABI classifies header failures before event and executable-body failures.
// Only malformed or unsupported IR needs a separate look at the header.
fn validate_header(
    policy: &CompiledPolicyInput,
    ir: Option<&IrPolicy>,
) -> Result<(), ResponseError> {
    let invalid = || ResponseError::new(FareErrorCode::PolicyInvalid, "invalid compiled IR");
    let header: serde_json::Value;
    let tzdb_version = if let Some(ir) = ir {
        Some(ir.tzdb_version.as_str())
    } else {
        let body = policy
            .compiled_ir
            .strip_prefix(policy_core::IR_PREFIX)
            .ok_or_else(invalid)?;
        header = serde_json::from_slice(body).map_err(|_| invalid())?;
        if header["profile"] != "real-time-m1" {
            return Err(ResponseError::new(
                FareErrorCode::OutOfProfile,
                "compiled IR profile is not real-time-m1",
            ));
        }
        header["tzdb_version"].as_str()
    };
    if tzdb_version != Some(&policy.tzdb_version) {
        return Err(ResponseError::new(
            FareErrorCode::PolicyDigestMismatch,
            "compiled IR tzdb_version differs from policy input",
        ));
    }
    Ok(())
}

impl EngineError {
    /// Stable numeric category shared with the C, WebAssembly and Python boundaries.
    #[must_use]
    pub fn boundary_code(&self) -> FareErrorCode {
        match self.code() {
            "POLICY_INVALID" => FareErrorCode::PolicyInvalid,
            "POLICY_DIGEST_MISMATCH" => FareErrorCode::PolicyDigestMismatch,
            "EVENT_INVALID" | "EVENT_ID_COLLISION" => FareErrorCode::EventInvalid,
            "OUT_OF_PROFILE" => FareErrorCode::OutOfProfile,
            "FUEL_EXHAUSTED" => FareErrorCode::FuelExhausted,
            "ARITHMETIC_OVERFLOW" | "MONEY_OVERFLOW" => FareErrorCode::ArithmeticOverflow,
            "INVALID_EVALUATION_TIME" | "INVALID_ARGUMENT" => FareErrorCode::InvalidArgument,
            _ => FareErrorCode::Internal,
        }
    }
}

fn engine_response_error(error: &EngineError) -> ResponseError {
    ResponseError::new(error.boundary_code(), error.to_string())
}

fn validate_event(event: &FareEvent) -> Result<(), ResponseError> {
    if event.schema_version != "1" {
        return Err(ResponseError::new(
            FareErrorCode::UnsupportedSchemaVersion,
            "FareEvent schema_version must be 1",
        ));
    }
    let event_type = EventType::try_from(event.event_type)
        .map_err(|_| ResponseError::new(FareErrorCode::EventInvalid, "unknown event_type value"))?;
    let detail = event.detail.as_ref().ok_or_else(|| {
        ResponseError::new(FareErrorCode::EventInvalid, "event detail is required")
    })?;
    if detail_type(detail) != event_type {
        return Err(ResponseError::new(
            FareErrorCode::EventInvalid,
            "event_type does not match the populated detail arm",
        ));
    }
    if event.source.is_none() {
        return Err(ResponseError::new(
            FareErrorCode::EventInvalid,
            "event source is required",
        ));
    }
    if event.service.as_ref().is_some_and(|service| {
        service.zone_refs.first().is_some_and(String::is_empty)
            || !service.zone_refs.windows(2).all(|pair| pair[0] < pair[1])
    }) {
        return Err(ResponseError::new(
            FareErrorCode::EventInvalid,
            "service zone_refs must be sorted and unique",
        ));
    }
    if event
        .quoted_price
        .as_ref()
        .is_some_and(|quote| quote.amount.is_none())
    {
        return Err(ResponseError::new(
            FareErrorCode::EventInvalid,
            "quoted price amount is required",
        ));
    }
    Ok(())
}

fn detail_type(detail: &fare_event::Detail) -> EventType {
    match detail {
        fare_event::Detail::TapIn(_) => EventType::TapIn,
        fare_event::Detail::TapOut(_) => EventType::TapOut,
        fare_event::Detail::Validate(_) => EventType::Validate,
        fare_event::Detail::Inspection(_) => EventType::Inspection,
        fare_event::Detail::PreselectedZonePurchase(_) => EventType::PreselectedZonePurchase,
        fare_event::Detail::Purchase(_) => EventType::Purchase,
        fare_event::Detail::Reversal(_) => EventType::Reversal,
        fare_event::Detail::Correction(_) => EventType::Correction,
        fare_event::Detail::ImportedEntitlement(_) => EventType::ImportedEntitlement,
        fare_event::Detail::CycleBoundary(_) => EventType::CycleBoundary,
        fare_event::Detail::PriceEpochReference(_) => EventType::PriceEpochReference,
    }
}

fn project_decision(value: decision::Outcome) -> Result<Decision, ResponseError> {
    let ledger_delta = value
        .ledger_delta
        .into_iter()
        .map(project_entry)
        .collect::<Result<Vec<_>, _>>()?;
    let period_totals = value
        .period_totals
        .into_iter()
        .map(|period| PeriodTotal {
            period_ref: period.period_ref,
            total: Some(project_amount(period.total)),
        })
        .collect();
    let settlement_instruction = Some(SettlementInstruction {
        action: if value.settlement_instruction.amount.minor_units == 0 {
            v1::settlement_instruction::Action::None
        } else {
            v1::settlement_instruction::Action::Collect
        }
        .into(),
        amount: Some(project_amount(value.settlement_instruction.amount)),
    });
    let entitlements = value
        .entitlements
        .into_iter()
        .map(|entitlement| DecisionEntitlement {
            entitlement_ref: entitlement.entitlement_ref,
            product_ref: entitlement.product_ref,
            valid_from: entitlement.valid_from,
            valid_until: entitlement.valid_until,
        })
        .collect();
    let plan = value
        .plan
        .into_iter()
        .map(|step| PlanStep {
            obligation_ref: step.obligation_ref,
            action: step.action,
            rule_ids: step.rule_ids.into(),
            event_ids: step.event_ids.into(),
        })
        .collect();
    let explanation = Some(ExplanationGraph {
        root_node_id: value.explanation.root_node_id().to_owned(),
        nodes: value
            .explanation
            .nodes()
            .iter()
            .map(|node| ExplanationNode {
                node_id: node.node_id().to_owned(),
                code: node.code().to_owned(),
                child_node_ids: node.child_node_ids().to_vec(),
                rule_ids: node.rule_ids().to_vec(),
                event_ids: node.event_ids().to_vec(),
                ledger_entry_ids: node.ledger_entry_ids().to_vec(),
            })
            .collect(),
    });
    Ok(Decision {
        schema_version: value.schema_version.to_owned(),
        decision_id: value.decision_id,
        account_version: value.account_version,
        coverage_status: CoverageStatus::Covered.into(),
        finality: Finality::Provisional.into(),
        ledger_delta,
        period_totals,
        settlement_instruction,
        entitlements,
        plan,
        explanation,
        authored_policy_digest: value.authored_policy_digest,
        compiled_ir_digest: value.compiled_ir_digest,
        policy_schema_version: value.policy_schema_version.to_owned(),
        tzdb_version: value.tzdb_version,
        solver_version: value.solver_version.to_owned(),
        solver_profile: SolverProfile::RealTime.into(),
        engine_artifact: value.engine_artifact.to_owned(),
        price_epoch_digests: value.price_epoch_digests,
        snapshot: vec![0],
    })
}

fn project_entry(value: decision::LedgerItem) -> Result<LedgerEntry, ResponseError> {
    let kind = match value.kind {
        EntryKind::Debit => LedgerEntryType::Debit,
        EntryKind::Credit => LedgerEntryType::Credit,
        EntryKind::EntitlementGrant => LedgerEntryType::EntitlementGrant,
        EntryKind::CapProgress => LedgerEntryType::CapProgress,
        EntryKind::CapReached => LedgerEntryType::CapReached,
    };
    let canonical_details_json = serde_json::to_vec(&value.details)
        .map_err(|error| ResponseError::new(FareErrorCode::Internal, error.to_string()))?;
    Ok(LedgerEntry {
        entry_id: value.entry_id,
        r#type: kind.into(),
        effective_at: value.effective_at,
        amount: value.amount.map(project_amount),
        rule_ids: value.rule_ids.into(),
        event_ids: value.event_ids.into(),
        product_ref: value.product_ref,
        accumulator_ref: value.accumulator_ref,
        canonical_details_json,
    })
}

fn project_amount(value: decision::Amount) -> DecisionMoneyAmount {
    DecisionMoneyAmount {
        minor_units: value.minor_units,
        currency: value.currency,
    }
}

// Decode each field exactly once. Prost normally accepts repeated singular fields
// with last-value-wins semantics, which the v1 SolveRequest contract forbids.
fn decode_request(mut bytes: &[u8]) -> Result<SolveRequest, BoundaryError> {
    let invalid = |e: prost::DecodeError| BoundaryError::InvalidProtobuf(e.to_string());
    let mut request = SolveRequest::default();
    let mut seen = 0_u16;
    while !bytes.is_empty() {
        let (tag, wire) = decode_key(&mut bytes).map_err(invalid)?;
        if matches!(wire, WireType::StartGroup | WireType::EndGroup) {
            return Err(BoundaryError::InvalidProtobuf(format!(
                "unsupported protobuf wire type {}",
                wire as u8
            )));
        }
        // Events (6), epochs (9), and unknown fields may repeat.
        if matches!(tag, 1..=5 | 7 | 8 | 10) {
            let bit = 1 << tag;
            if seen & bit != 0 {
                return Err(BoundaryError::InvalidProtobuf(format!(
                    "duplicate singular SolveRequest field {tag}"
                )));
            }
            seen |= bit;
        }
        request
            .merge_field(tag, wire, &mut bytes, DecodeContext::default())
            .map_err(invalid)?;
    }
    Ok(request)
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::{solve, BoundaryError, ABI_MAJOR, ABI_MINOR};
    use fare_solver_proto_smoke::v1::{self, CoverageStatus, Finality, LedgerEntryType};
    use fare_solver_proto_smoke::v1::{
        fare_event, solve_response, CompiledPolicyInput, EventSource, EventType, FareEvent,
        ServiceAttributes, SolveRequest, SolveResponse, SolverProfile, ValidateData,
    };
    use serde_json::{json, Value};

    use policy_core::compile_json;
    use prost::Message;
    use std::error::Error;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn repository() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn request() -> Result<SolveRequest, Box<dyn Error>> {
        let policy = compile_json(&fs::read(
            repository().join("conformance/CF-P01/flat-single/policy.json"),
        )?)?;
        Ok(SolveRequest {
            schema_version: "1".to_owned(),
            request_id: "request_cf_p01_flat_single".to_owned(),
            abi_major: ABI_MAJOR,
            abi_minor: ABI_MINOR,
            policy: Some(CompiledPolicyInput {
                compiled_ir: policy.ir().to_vec(),
                authored_policy_digest: policy.authored_policy_digest().to_owned(),
                compiled_ir_digest: policy.compiled_ir_digest().to_owned(),
                policy_schema_version: "1.0".to_owned(),
                tzdb_version: "2026a".to_owned(),
            }),
            events: vec![FareEvent {
                schema_version: "1".to_owned(),
                event_id: "evt_cf_p01_validate".to_owned(),
                account_ref: "acct_cf_p01_test".to_owned(),
                credential_ref: Some("cred_cf_p01_test".to_owned()),
                event_type: EventType::Validate.into(),
                occurred_at: "2026-03-10T08:00:00Z".to_owned(),
                source: Some(EventSource {
                    source_id: "validator_cf_p01".to_owned(),
                    source_sequence: 1,
                }),
                service: Some(ServiceAttributes {
                    operator_ref: Some("operator_test".to_owned()),
                    mode: Some("bus".to_owned()),
                    route_ref: Some("route_test".to_owned()),
                    stop_ref: Some("stop_test_a".to_owned()),
                    ..ServiceAttributes::default()
                }),
                detail: Some(fare_event::Detail::Validate(ValidateData {
                    validator_ref: Some("validator_cf_p01".to_owned()),
                })),
                ..FareEvent::default()
            }],
            evaluation_time: "2026-03-10T10:00:00Z".to_owned(),
            profile: SolverProfile::RealTime.into(),
            ..SolveRequest::default()
        })
    }

    #[test]
    fn cf_p01_matches_every_expected_decision_field() -> Result<(), Box<dyn Error>> {
        let request = request()?;
        let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
        assert_eq!(response.request_id, request.request_id);
        let Some(solve_response::Outcome::Decision(actual)) = response.outcome else {
            return Err("expected successful Decision outcome".into());
        };
        let expected: Value = serde_json::from_slice(&fs::read(
            repository().join("conformance/CF-P01/flat-single/expected-decision.json"),
        )?)?;
        assert_eq!(actual.coverage_status(), CoverageStatus::Covered);
        assert_eq!(actual.finality(), Finality::Provisional);
        assert_eq!(actual.solver_profile(), SolverProfile::RealTime);
        assert_eq!(actual.snapshot, [0]);
        assert!(actual.entitlements.is_empty() && actual.period_totals.is_empty());
        let [entry] = actual.ledger_delta.as_slice() else {
            return Err("expected one debit".into());
        };
        let [step] = actual.plan.as_slice() else {
            return Err("expected one plan step".into());
        };
        let graph = actual.explanation.as_ref().ok_or("missing graph")?;
        let [node] = graph.nodes.as_slice() else {
            return Err("expected one proof node".into());
        };
        let settlement = actual
            .settlement_instruction
            .as_ref()
            .ok_or("missing settlement")?;
        assert_eq!(
            settlement.action(),
            v1::settlement_instruction::Action::Collect
        );
        assert_eq!(entry.r#type(), LedgerEntryType::Debit);
        assert_eq!(entry.amount, settlement.amount);
        assert!(entry.product_ref.is_none() && entry.accumulator_ref.is_none());
        let amount = entry.amount.as_ref().ok_or("missing debit amount")?;
        assert_eq!(
            entry.canonical_details_json,
            serde_json::to_vec(&expected["ledger_delta"][0]["details"])?
        );
        let amount = json!({"minor_units": amount.minor_units, "currency": amount.currency});
        let observed = json!({
            "account_version": actual.account_version,
            "decision_id": actual.decision_id,
            "schema_version": actual.schema_version,
            "policy_schema_version": actual.policy_schema_version,
            "authored_policy_digest": actual.authored_policy_digest,
            "compiled_ir_digest": actual.compiled_ir_digest,
            "solver_version": actual.solver_version,
            "tzdb_version": actual.tzdb_version,
            "engine_artifact": actual.engine_artifact,
            "price_epoch_digests": actual.price_epoch_digests,
            "coverage_status": "covered", "finality": "provisional",
            "solver_profile": "real-time", "snapshot": "AA==",
            "entitlements": [], "period_totals": [],
            "settlement_instruction": {"action": "collect", "amount": amount},
            "ledger_delta": [{
                "entry_id": entry.entry_id, "effective_at": entry.effective_at,
                "rule_ids": entry.rule_ids, "event_ids": entry.event_ids,
                "amount": amount, "type": "debit",
                "details": serde_json::from_slice::<Value>(&entry.canonical_details_json)?
            }],
            "plan": [{
                "action": step.action, "obligation_ref": step.obligation_ref,
                "event_ids": step.event_ids, "rule_ids": step.rule_ids
            }],
            "explanation": {"root_node_id": graph.root_node_id, "nodes": [{
                "node_id": node.node_id, "code": node.code, "child_node_ids": node.child_node_ids,
                "event_ids": node.event_ids, "rule_ids": node.rule_ids,
                "ledger_entry_ids": node.ledger_entry_ids
            }]}
        });
        assert_eq!(observed, expected);
        Ok(())
    }

    #[test]
    fn malformed_and_duplicate_singular_requests_are_rejected() {
        for bytes in [
            &[0xff][..],
            &[0x08, 0x01, 0x08, 0x01],
            &[0x18, 1, 0x18, 1],
            &[0x0a, 1, b'1', 0x0a, 1, b'1'],
            &[0x0a, 3, 0],
            &[0x5b, 0x5c],
        ] {
            assert!(
                matches!(solve(bytes), Err(BoundaryError::InvalidProtobuf(_))),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn repeated_unknown_fields_do_not_change_the_response() -> Result<(), Box<dyn Error>> {
        let mut bytes = request()?.encode_to_vec();
        let response = solve(&bytes)?;
        bytes.extend_from_slice(&[0x58, 1, 0x58, 2]);
        assert_eq!(solve(&bytes)?, response);
        Ok(())
    }

    #[test]
    fn protobuf_deduplication_keeps_unpriced_fields() -> Result<(), Box<dyn Error>> {
        let mut request = request()?;
        let single = solve(&request.encode_to_vec())?;
        request.events.push(request.events[0].clone());
        assert_eq!(single, solve(&request.encode_to_vec())?);
        request.events[1].credential_ref = Some("cred_test_other".to_owned());
        let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
        let Some(solve_response::Outcome::Error(error)) = response.outcome else {
            return Err("accepted conflicting duplicate".into());
        };
        assert_eq!(
            error.code(),
            fare_solver_proto_smoke::v1::FareErrorCode::EventInvalid
        );
        Ok(())
    }

    #[test]
    fn a_valid_inspection_is_outside_single_tap_pricing() -> Result<(), Box<dyn Error>> {
        let mut request = request()?;
        request.events[0].event_type = EventType::Inspection.into();
        request.events[0].detail = Some(fare_event::Detail::Inspection(v1::InspectionData {
            outcome: "valid".into(),
            inspection_ref: None,
        }));
        let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
        let Some(solve_response::Outcome::Error(error)) = response.outcome else {
            return Err("billed an inspection".into());
        };
        assert_eq!(error.code(), v1::FareErrorCode::OutOfProfile);
        Ok(())
    }

    #[test]
    fn malformed_headers_keep_abi_error_categories() -> Result<(), Box<dyn Error>> {
        use v1::FareErrorCode::{OutOfProfile, PolicyDigestMismatch, PolicyInvalid};
        for (body, expected) in [
            (json!([]), OutOfProfile),
            (json!({"tzdb_version":"2026a"}), OutOfProfile),
            (json!({"profile":"real-time-m1"}), PolicyDigestMismatch),
            (
                json!({"profile":"real-time-m1","tzdb_version":"2026a"}),
                PolicyInvalid,
            ),
        ] {
            let mut request = request()?;
            let input = request.policy.as_mut().ok_or("missing policy")?;
            input.compiled_ir = policy_core::IR_PREFIX.to_vec();
            serde_json::to_writer(&mut input.compiled_ir, &body)?;
            input.compiled_ir_digest = policy_core::digest_bytes(&input.compiled_ir);
            let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
            let Some(solve_response::Outcome::Error(error)) = response.outcome else {
                return Err("accepted invalid header".into());
            };
            assert_eq!(error.code(), expected, "{body}");
        }
        Ok(())
    }

    #[test]
    fn digest_failure_is_a_typed_response_without_decision() -> Result<(), Box<dyn Error>> {
        let mut request = request()?;
        for field in ["authored", "compiled", "tzdb"] {
            let mut input = request.policy.clone().ok_or("policy is absent")?;
            let wrong = format!("sha256:{}", "0".repeat(64));
            match field {
                "authored" => input.authored_policy_digest = wrong,
                "compiled" => input.compiled_ir_digest = wrong,
                _ => input.tzdb_version = "2024a".into(),
            }
            let original = request.policy.replace(input);
            let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
            let Some(solve_response::Outcome::Error(error)) = response.outcome else {
                return Err("expected error outcome".into());
            };
            assert_eq!(
                error.code(),
                fare_solver_proto_smoke::v1::FareErrorCode::PolicyDigestMismatch,
                "{field}"
            );
            request.policy = original;
        }
        Ok(())
    }
}
