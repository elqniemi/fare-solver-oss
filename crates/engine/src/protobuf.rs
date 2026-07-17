use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use base64::Engine as _;
use fare_solver_proto_smoke::v1::{
    self, fare_event, solve_response, CompiledPolicyInput, CoverageStatus, Decision,
    DecisionEntitlement, DecisionMoneyAmount, EngineError as ProtoEngineError, EventType,
    ExplanationGraph, ExplanationNode, FareErrorCode, FareEvent, Finality, LedgerEntry,
    LedgerEntryType, PeriodTotal, PlanStep, SettlementInstruction, SolveRequest, SolveResponse,
    SolverProfile,
};
use prost::Message;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{solve_ir, EngineError};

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
    reject_duplicate_request_fields(request_bytes)?;
    let request = SolveRequest::decode(request_bytes)
        .map_err(|error| BoundaryError::InvalidProtobuf(error.to_string()))?;
    let request_id = request.request_id.clone();
    let outcome = match execute_request(request) {
        Ok(decision) => solve_response::Outcome::Decision(decision),
        Err(error) => solve_response::Outcome::Error(ProtoEngineError {
            code: error.code.into(),
            message: error.message,
            issues: Vec::new(),
        }),
    };
    let response = SolveResponse {
        schema_version: "1".to_owned(),
        request_id,
        outcome: Some(outcome),
    };
    let mut output = Vec::with_capacity(response.encoded_len());
    response
        .encode(&mut output)
        .map_err(|error| BoundaryError::Serialization(error.to_string()))?;
    Ok(output)
}

fn execute_request(request: SolveRequest) -> Result<Decision, ResponseError> {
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

    let policy = request.policy.ok_or_else(|| {
        ResponseError::new(
            FareErrorCode::InvalidArgument,
            "compiled policy is required",
        )
    })?;
    validate_policy_input(&policy)?;
    let events = request
        .events
        .into_iter()
        .map(event_to_json)
        .collect::<Result<Vec<_>, _>>()?;
    let events_json = serde_json::to_vec(&events)
        .map_err(|error| ResponseError::new(FareErrorCode::Internal, error.to_string()))?;
    let decision_json = solve_ir(
        &policy.compiled_ir,
        &policy.authored_policy_digest,
        &events_json,
        &request.evaluation_time,
    )
    .map_err(|error| engine_response_error(&error))?;
    decision_from_json(&decision_json)
}

fn validate_policy_input(policy: &CompiledPolicyInput) -> Result<(), ResponseError> {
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
    let body = policy
        .compiled_ir
        .strip_prefix(b"FSIR\0\x01")
        .ok_or_else(|| {
            ResponseError::new(
                FareErrorCode::PolicyInvalid,
                "compiled IR prefix is invalid",
            )
        })?;
    let ir: Value = serde_json::from_slice(body)
        .map_err(|error| ResponseError::new(FareErrorCode::PolicyInvalid, error.to_string()))?;
    if ir.get("profile").and_then(Value::as_str) != Some("real-time-m1") {
        return Err(ResponseError::new(
            FareErrorCode::OutOfProfile,
            "compiled IR profile is not real-time-m1",
        ));
    }
    if ir.get("tzdb_version").and_then(Value::as_str) != Some(policy.tzdb_version.as_str()) {
        return Err(ResponseError::new(
            FareErrorCode::PolicyDigestMismatch,
            "compiled IR tzdb_version differs from policy input",
        ));
    }
    Ok(())
}

fn valid_digest(value: &str) -> bool {
    value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn digest_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("sha256:{digest:x}")
}

fn engine_response_error(error: &EngineError) -> ResponseError {
    let code = match error.code() {
        "POLICY_INVALID" => FareErrorCode::PolicyInvalid,
        "POLICY_DIGEST_MISMATCH" => FareErrorCode::PolicyDigestMismatch,
        "EVENT_INVALID" | "EVENT_ID_COLLISION" => FareErrorCode::EventInvalid,
        "OUT_OF_PROFILE" => FareErrorCode::OutOfProfile,
        "FUEL_EXHAUSTED" => FareErrorCode::FuelExhausted,
        "ARITHMETIC_OVERFLOW" | "MONEY_OVERFLOW" => FareErrorCode::ArithmeticOverflow,
        "INVALID_EVALUATION_TIME" | "INVALID_ARGUMENT" => FareErrorCode::InvalidArgument,
        _ => FareErrorCode::Internal,
    };
    ResponseError::new(code, error.to_string())
}

fn event_to_json(event: FareEvent) -> Result<Value, ResponseError> {
    if event.schema_version != "1" {
        return Err(ResponseError::new(
            FareErrorCode::UnsupportedSchemaVersion,
            "FareEvent schema_version must be 1",
        ));
    }
    let event_type = EventType::try_from(event.event_type)
        .map_err(|_| ResponseError::new(FareErrorCode::EventInvalid, "unknown event_type value"))?;
    let detail = event.detail.ok_or_else(|| {
        ResponseError::new(FareErrorCode::EventInvalid, "event detail is required")
    })?;
    if detail_type(&detail) != event_type {
        return Err(ResponseError::new(
            FareErrorCode::EventInvalid,
            "event_type does not match the populated detail arm",
        ));
    }
    let source = event.source.ok_or_else(|| {
        ResponseError::new(FareErrorCode::EventInvalid, "event source is required")
    })?;
    let mut object = Map::new();
    object.insert("schema_version".to_owned(), json!(event.schema_version));
    object.insert("event_id".to_owned(), json!(event.event_id));
    object.insert("account_ref".to_owned(), json!(event.account_ref));
    insert_option(&mut object, "credential_ref", event.credential_ref);
    if !event.rider_slot_refs.is_empty() {
        object.insert("rider_slot_refs".to_owned(), json!(event.rider_slot_refs));
    }
    object.insert("event_type".to_owned(), json!(event_type_name(event_type)));
    object.insert("occurred_at".to_owned(), json!(event.occurred_at));
    object.insert(
        "source".to_owned(),
        json!({
            "source_id": source.source_id,
            "source_sequence": source.source_sequence
        }),
    );
    if let Some(service) = event.service {
        if !is_sorted_unique(&service.zone_refs) {
            return Err(ResponseError::new(
                FareErrorCode::EventInvalid,
                "service zone_refs must be sorted and unique",
            ));
        }
        let mut value = Map::new();
        insert_option(&mut value, "operator_ref", service.operator_ref);
        insert_option(&mut value, "network_ref", service.network_ref);
        insert_option(&mut value, "mode", service.mode);
        insert_option(&mut value, "route_ref", service.route_ref);
        insert_option(&mut value, "service_class", service.service_class);
        insert_option(&mut value, "direction", service.direction);
        insert_option(&mut value, "stop_ref", service.stop_ref);
        insert_option(&mut value, "origin_stop_ref", service.origin_stop_ref);
        insert_option(
            &mut value,
            "destination_stop_ref",
            service.destination_stop_ref,
        );
        if !service.zone_refs.is_empty() {
            value.insert("zone_refs".to_owned(), json!(service.zone_refs));
        }
        if let Some(distance) = service.distance {
            value.insert(
                "distance".to_owned(),
                json!({"value": distance.value, "unit": distance.unit, "source": distance.source}),
            );
        }
        if let Some(stops) = service.stop_sequence {
            value.insert(
                "stop_sequence".to_owned(),
                json!({
                    "origin_sequence": stops.origin_sequence,
                    "destination_sequence": stops.destination_sequence,
                    "stops_travelled": stops.stops_travelled
                }),
            );
        }
        object.insert("service".to_owned(), Value::Object(value));
    }
    if let Some(quote) = event.quoted_price {
        let amount = quote.amount.ok_or_else(|| {
            ResponseError::new(
                FareErrorCode::EventInvalid,
                "quoted price amount is required",
            )
        })?;
        let mut value = Map::new();
        value.insert("quote_ref".to_owned(), json!(quote.quote_ref));
        value.insert(
            "amount".to_owned(),
            json!({"amount_minor": amount.minor_units, "currency": amount.currency}),
        );
        value.insert("valid_from".to_owned(), json!(quote.valid_from));
        value.insert("valid_until".to_owned(), json!(quote.valid_until));
        value.insert("product_ref".to_owned(), json!(quote.product_ref));
        insert_option(&mut value, "price_epoch_digest", quote.price_epoch_digest);
        object.insert("quoted_price".to_owned(), Value::Object(value));
    }
    object.insert("event_data".to_owned(), detail_to_json(detail));
    Ok(Value::Object(object))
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

fn event_type_name(kind: EventType) -> &'static str {
    match kind {
        EventType::Unspecified => "unspecified",
        EventType::TapIn => "tap_in",
        EventType::TapOut => "tap_out",
        EventType::Validate => "validate",
        EventType::Inspection => "inspection",
        EventType::PreselectedZonePurchase => "preselected_zone_purchase",
        EventType::Purchase => "purchase",
        EventType::Reversal => "reversal",
        EventType::Correction => "correction",
        EventType::ImportedEntitlement => "imported_entitlement",
        EventType::CycleBoundary => "cycle_boundary",
        EventType::PriceEpochReference => "price_epoch_reference",
    }
}

#[allow(clippy::too_many_lines)]
fn detail_to_json(detail: fare_event::Detail) -> Value {
    match detail {
        fare_event::Detail::TapIn(data) => {
            optional_detail("tap_in", "validator_ref", data.validator_ref)
        }
        fare_event::Detail::TapOut(data) => {
            optional_detail("tap_out", "validator_ref", data.validator_ref)
        }
        fare_event::Detail::Validate(data) => {
            optional_detail("validate", "validator_ref", data.validator_ref)
        }
        fare_event::Detail::Inspection(data) => {
            let mut value = Map::new();
            value.insert("kind".to_owned(), json!("inspection"));
            value.insert("outcome".to_owned(), json!(data.outcome));
            insert_option(&mut value, "inspection_ref", data.inspection_ref);
            Value::Object(value)
        }
        fare_event::Detail::PreselectedZonePurchase(data) => json!({
            "kind": "preselected_zone_purchase",
            "product_ref": data.product_ref,
            "selected_zone_refs": data.selected_zone_refs,
            "quantity": data.quantity
        }),
        fare_event::Detail::Purchase(data) => json!({
            "kind": "purchase", "product_ref": data.product_ref, "quantity": data.quantity
        }),
        fare_event::Detail::Reversal(data) => json!({
            "kind": "reversal",
            "target_event_id": data.target_event_id,
            "reason_code": data.reason_code
        }),
        fare_event::Detail::Correction(data) => json!({
            "kind": "correction",
            "target_event_id": data.target_event_id,
            "replacement_event_id": data.replacement_event_id,
            "reason_code": data.reason_code
        }),
        fare_event::Detail::ImportedEntitlement(data) => {
            let mut value = Map::new();
            value.insert("kind".to_owned(), json!("imported_entitlement"));
            value.insert("entitlement_ref".to_owned(), json!(data.entitlement_ref));
            value.insert("product_ref".to_owned(), json!(data.product_ref));
            value.insert("valid_from".to_owned(), json!(data.valid_from));
            value.insert("valid_until".to_owned(), json!(data.valid_until));
            if let Some(uses) = data.remaining_uses {
                value.insert("remaining_uses".to_owned(), json!(uses));
            }
            Value::Object(value)
        }
        fare_event::Detail::CycleBoundary(data) => json!({
            "kind": "cycle_boundary", "cycle_ref": data.cycle_ref, "boundary": data.boundary
        }),
        fare_event::Detail::PriceEpochReference(data) => json!({
            "kind": "price_epoch_reference", "price_epoch_digest": data.price_epoch_digest
        }),
    }
}

fn optional_detail(kind: &str, name: &str, value: Option<String>) -> Value {
    let mut object = Map::new();
    object.insert("kind".to_owned(), json!(kind));
    insert_option(&mut object, name, value);
    Value::Object(object)
}

fn insert_option(object: &mut Map<String, Value>, name: &str, value: Option<String>) {
    if let Some(value) = value {
        object.insert(name.to_owned(), Value::String(value));
    }
}

fn is_sorted_unique(values: &[String]) -> bool {
    values.windows(2).all(|pair| pair[0] < pair[1])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionJson {
    schema_version: String,
    decision_id: String,
    account_version: u64,
    coverage_status: String,
    finality: String,
    ledger_delta: Vec<LedgerJson>,
    period_totals: Vec<PeriodJson>,
    settlement_instruction: SettlementJson,
    entitlements: Vec<EntitlementJson>,
    plan: Vec<PlanJson>,
    explanation: ExplanationJson,
    authored_policy_digest: String,
    compiled_ir_digest: String,
    policy_schema_version: String,
    tzdb_version: String,
    solver_version: String,
    solver_profile: String,
    engine_artifact: String,
    price_epoch_digests: Vec<String>,
    snapshot: String,
}

#[derive(Deserialize)]
struct MoneyJson {
    minor_units: i64,
    currency: String,
}

#[derive(Deserialize)]
struct LedgerJson {
    entry_id: String,
    #[serde(rename = "type")]
    kind: String,
    effective_at: String,
    amount: Option<MoneyJson>,
    rule_ids: Vec<String>,
    event_ids: Vec<String>,
    product_ref: Option<String>,
    accumulator_ref: Option<String>,
    details: Value,
}

#[derive(Deserialize)]
struct PeriodJson {
    period_ref: String,
    total: MoneyJson,
}

#[derive(Deserialize)]
struct SettlementJson {
    action: String,
    amount: MoneyJson,
}

#[derive(Deserialize)]
struct EntitlementJson {
    entitlement_ref: String,
    product_ref: String,
    valid_from: String,
    valid_until: String,
}

#[derive(Deserialize)]
struct PlanJson {
    obligation_ref: String,
    action: String,
    rule_ids: Vec<String>,
    event_ids: Vec<String>,
}

#[derive(Deserialize)]
struct ExplanationJson {
    root_node_id: String,
    nodes: Vec<NodeJson>,
}

#[derive(Deserialize)]
struct NodeJson {
    node_id: String,
    code: String,
    child_node_ids: Vec<String>,
    rule_ids: Vec<String>,
    event_ids: Vec<String>,
    ledger_entry_ids: Vec<String>,
}

fn decision_from_json(bytes: &[u8]) -> Result<Decision, ResponseError> {
    let value: DecisionJson = serde_json::from_slice(bytes)
        .map_err(|error| ResponseError::new(FareErrorCode::Internal, error.to_string()))?;
    let coverage_status = match value.coverage_status.as_str() {
        "covered" => CoverageStatus::Covered,
        "not_covered" => CoverageStatus::NotCovered,
        "incomplete" => CoverageStatus::Incomplete,
        _ => return Err(invalid_decision("unknown coverage_status")),
    };
    let finality = match value.finality.as_str() {
        "provisional" => Finality::Provisional,
        "finalized" => Finality::Finalized,
        "revised" => Finality::Revised,
        _ => return Err(invalid_decision("unknown finality")),
    };
    let solver_profile = match value.solver_profile.as_str() {
        "real-time" => SolverProfile::RealTime,
        "extended-reconciliation" => SolverProfile::ExtendedReconciliation,
        _ => return Err(invalid_decision("unknown solver_profile")),
    };
    let ledger_delta = value
        .ledger_delta
        .into_iter()
        .map(ledger_from_json)
        .collect::<Result<Vec<_>, _>>()?;
    let period_totals = value
        .period_totals
        .into_iter()
        .map(|period| PeriodTotal {
            period_ref: period.period_ref,
            total: Some(money_from_json(period.total)),
        })
        .collect();
    let settlement_instruction = Some(SettlementInstruction {
        action: settlement_action(&value.settlement_instruction.action)?.into(),
        amount: Some(money_from_json(value.settlement_instruction.amount)),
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
            rule_ids: step.rule_ids,
            event_ids: step.event_ids,
        })
        .collect();
    let explanation = Some(ExplanationGraph {
        root_node_id: value.explanation.root_node_id,
        nodes: value
            .explanation
            .nodes
            .into_iter()
            .map(|node| ExplanationNode {
                node_id: node.node_id,
                code: node.code,
                child_node_ids: node.child_node_ids,
                rule_ids: node.rule_ids,
                event_ids: node.event_ids,
                ledger_entry_ids: node.ledger_entry_ids,
            })
            .collect(),
    });
    let snapshot = base64::engine::general_purpose::STANDARD
        .decode(value.snapshot)
        .map_err(|error| invalid_decision(error.to_string()))?;
    Ok(Decision {
        schema_version: value.schema_version,
        decision_id: value.decision_id,
        account_version: value.account_version,
        coverage_status: coverage_status.into(),
        finality: finality.into(),
        ledger_delta,
        period_totals,
        settlement_instruction,
        entitlements,
        plan,
        explanation,
        authored_policy_digest: value.authored_policy_digest,
        compiled_ir_digest: value.compiled_ir_digest,
        policy_schema_version: value.policy_schema_version,
        tzdb_version: value.tzdb_version,
        solver_version: value.solver_version,
        solver_profile: solver_profile.into(),
        engine_artifact: value.engine_artifact,
        price_epoch_digests: value.price_epoch_digests,
        snapshot,
    })
}

fn ledger_from_json(value: LedgerJson) -> Result<LedgerEntry, ResponseError> {
    let kind = match value.kind.as_str() {
        "debit" => LedgerEntryType::Debit,
        "credit" => LedgerEntryType::Credit,
        "entitlement_grant" => LedgerEntryType::EntitlementGrant,
        "entitlement_expiry" => LedgerEntryType::EntitlementExpiry,
        "cap_progress" => LedgerEntryType::CapProgress,
        "cap_reached" => LedgerEntryType::CapReached,
        "product_replacement" => LedgerEntryType::ProductReplacement,
        "incomplete_journey" => LedgerEntryType::IncompleteJourney,
        "manual_adjustment" => LedgerEntryType::ManualAdjustment,
        "clearing_allocation" => LedgerEntryType::ClearingAllocation,
        "period_finalization" => LedgerEntryType::PeriodFinalization,
        "period_revision" => LedgerEntryType::PeriodRevision,
        "tier_discount" => LedgerEntryType::TierDiscount,
        "deductible_progress" => LedgerEntryType::DeductibleProgress,
        _ => return Err(invalid_decision("unknown ledger entry type")),
    };
    let canonical_details_json =
        serde_json::to_vec(&value.details).map_err(|error| invalid_decision(error.to_string()))?;
    Ok(LedgerEntry {
        entry_id: value.entry_id,
        r#type: kind.into(),
        effective_at: value.effective_at,
        amount: value.amount.map(money_from_json),
        rule_ids: value.rule_ids,
        event_ids: value.event_ids,
        product_ref: value.product_ref,
        accumulator_ref: value.accumulator_ref,
        canonical_details_json,
    })
}

fn money_from_json(value: MoneyJson) -> DecisionMoneyAmount {
    DecisionMoneyAmount {
        minor_units: value.minor_units,
        currency: value.currency,
    }
}

fn settlement_action(action: &str) -> Result<v1::settlement_instruction::Action, ResponseError> {
    match action {
        "collect" => Ok(v1::settlement_instruction::Action::Collect),
        "refund" => Ok(v1::settlement_instruction::Action::Refund),
        "none" => Ok(v1::settlement_instruction::Action::None),
        _ => Err(invalid_decision("unknown settlement action")),
    }
}

fn invalid_decision(message: impl Into<String>) -> ResponseError {
    ResponseError::new(FareErrorCode::Internal, message)
}

fn reject_duplicate_request_fields(bytes: &[u8]) -> Result<(), BoundaryError> {
    let mut remaining = bytes;
    let mut seen = BTreeSet::new();
    while !remaining.is_empty() {
        let key = take_varint(&mut remaining)?;
        if key == 0 {
            return Err(BoundaryError::InvalidProtobuf(
                "protobuf field key is zero".to_owned(),
            ));
        }
        let field = u32::try_from(key >> 3).map_err(|_| {
            BoundaryError::InvalidProtobuf("protobuf field number overflows".to_owned())
        })?;
        if matches!(field, 1 | 2 | 3 | 4 | 5 | 7 | 8 | 10) && !seen.insert(field) {
            return Err(BoundaryError::InvalidProtobuf(format!(
                "duplicate singular SolveRequest field {field}"
            )));
        }
        skip_wire_value(&mut remaining, (key & 7) as u8)?;
    }
    Ok(())
}

fn take_varint(bytes: &mut &[u8]) -> Result<u64, BoundaryError> {
    let mut value = 0_u64;
    for shift in (0..70).step_by(7) {
        let Some((&byte, rest)) = bytes.split_first() else {
            return Err(BoundaryError::InvalidProtobuf(
                "truncated protobuf varint".to_owned(),
            ));
        };
        *bytes = rest;
        if shift == 63 && byte > 1 {
            return Err(BoundaryError::InvalidProtobuf(
                "protobuf varint overflows u64".to_owned(),
            ));
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(BoundaryError::InvalidProtobuf(
        "protobuf varint is too long".to_owned(),
    ))
}

fn skip_wire_value(bytes: &mut &[u8], wire_type: u8) -> Result<(), BoundaryError> {
    let length = match wire_type {
        0 => {
            take_varint(bytes)?;
            return Ok(());
        }
        1 => 8,
        2 => usize::try_from(take_varint(bytes)?).map_err(|_| {
            BoundaryError::InvalidProtobuf("length-delimited field overflows usize".to_owned())
        })?,
        5 => 4,
        _ => {
            return Err(BoundaryError::InvalidProtobuf(format!(
                "unsupported protobuf wire type {wire_type}"
            )))
        }
    };
    if bytes.len() < length {
        return Err(BoundaryError::InvalidProtobuf(
            "truncated protobuf field".to_owned(),
        ));
    }
    *bytes = &bytes[length..];
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{decision_from_json, solve, BoundaryError, ABI_MAJOR, ABI_MINOR};
    use fare_solver_proto_smoke::v1::{
        fare_event, solve_response, CompiledPolicyInput, EventSource, EventType, FareEvent,
        ServiceAttributes, SolveRequest, SolveResponse, SolverProfile, ValidateData,
    };
    use policy_core::compile_json;
    use prost::Message;
    use sha2::{Digest, Sha256};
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
                compiled_ir_digest: format!("sha256:{:x}", Sha256::digest(policy.ir())),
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
        let expected = decision_from_json(&fs::read(
            repository().join("conformance/CF-P01/flat-single/expected-decision.json"),
        )?)
        .map_err(|error| error.message)?;
        assert_eq!(actual, expected);
        Ok(())
    }

    #[test]
    fn malformed_and_duplicate_singular_requests_are_rejected() {
        assert!(matches!(
            solve(&[0xff]),
            Err(BoundaryError::InvalidProtobuf(_))
        ));
        assert!(matches!(
            solve(&[0x08, 0x01, 0x08, 0x01]),
            Err(BoundaryError::InvalidProtobuf(_))
        ));
    }

    #[test]
    fn digest_failure_is_a_typed_response_without_decision() -> Result<(), Box<dyn Error>> {
        let mut request = request()?;
        request
            .policy
            .as_mut()
            .ok_or("policy is absent")?
            .compiled_ir_digest = format!("sha256:{}", "0".repeat(64));
        let response = SolveResponse::decode(solve(&request.encode_to_vec())?.as_slice())?;
        let Some(solve_response::Outcome::Error(error)) = response.outcome else {
            return Err("expected error outcome".into());
        };
        assert_eq!(
            error.code(),
            fare_solver_proto_smoke::v1::FareErrorCode::PolicyDigestMismatch
        );
        Ok(())
    }
}
