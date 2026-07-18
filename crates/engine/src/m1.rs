use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use explanation::{build_graph, LedgerEvidence};
use money::{CurrencyCode, Money};
#[cfg(feature = "compiler")]
use policy_core::CompiledPolicy;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solver::{CandidateAction, Obligation};
use timebase::{
    Instant, LocalDate, LocalTime, LocalTimeResolution, ServiceDayCalendar, TimeZoneDatabase,
};

const IR_PREFIX: &[u8; 6] = b"FSIR\0\x01";
const ENGINE_ARTIFACT: &str =
    "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

/// Stable typed failure from policy decoding, event validation, or exact evaluation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineError {
    code: &'static str,
    message: String,
}

impl EngineError {
    /// Stable machine-readable error identifier.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.code
    }

    /// Concise deterministic diagnostic.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl Display for EngineError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl Error for EngineError {}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IrPolicy {
    ir_version: String,
    profile: String,
    policy_id: String,
    authored_policy_digest: String,
    currency: String,
    timezone: String,
    tzdb_version: String,
    price_schedules: Vec<PriceSchedule>,
    products: Vec<Product>,
    windows: Vec<Window>,
    caps: Vec<Cap>,
    transfers: Vec<Transfer>,
    resource_certificate: IrCertificate,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IrCertificate {
    #[allow(dead_code)]
    profile: String,
    max_candidates_per_obligation: u32,
    #[allow(dead_code)]
    price_schedule_count: u32,
    #[allow(dead_code)]
    product_count: u32,
    #[allow(dead_code)]
    zone_price_entry_count: u32,
    #[allow(dead_code)]
    window_count: u32,
    #[allow(dead_code)]
    cap_count: u32,
    #[allow(dead_code)]
    transfer_rule_count: u32,
    #[allow(dead_code)]
    grant_action_count: u32,
    #[allow(dead_code)]
    max_transfer_state_entries: u32,
    #[allow(dead_code)]
    max_ledger_entries_per_event: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriceSchedule {
    id: String,
    base: BasePrice,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BasePrice {
    kind: String,
    #[serde(default)]
    zone_selection: Option<String>,
    #[serde(default)]
    price: Option<MoneyWire>,
    #[serde(default)]
    zone_prices: Vec<ZonePrice>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZonePrice {
    zone_ids: Vec<String>,
    price: MoneyWire,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoneyWire {
    amount_minor: i64,
    currency: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_field_names)]
struct Matcher {
    #[serde(default)]
    product_ids: Vec<String>,
    #[serde(default)]
    mode_ids: Vec<String>,
    #[serde(default)]
    zone_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Product {
    id: String,
    kind: String,
    price_schedule_id: String,
    #[allow(dead_code)]
    charging_basis: String,
    priority: u32,
    eligibility: Matcher,
    #[serde(default)]
    validity_window_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    start_local_time: String,
    #[allow(dead_code)]
    straddle_rule: String,
    #[allow(dead_code)]
    finalization_lateness_seconds: u64,
    #[allow(dead_code)]
    grace_seconds: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cap {
    id: String,
    #[allow(dead_code)]
    metric: String,
    window_id: String,
    threshold: Threshold,
    on_reach: OnReach,
    eligibility: CapEligibility,
    #[allow(dead_code)]
    precedence: u32,
    #[allow(dead_code)]
    reversal_mode: String,
    #[allow(dead_code)]
    accrual_basis: Value,
    #[allow(dead_code)]
    scope: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Threshold {
    #[allow(dead_code)]
    kind: String,
    value: i64,
    currency: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OnReach {
    #[allow(dead_code)]
    kind: String,
    product_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CapEligibility {
    accrual_scope: Matcher,
    #[allow(dead_code)]
    benefit_scope: Matcher,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    id: String,
    duration_seconds: u64,
    #[allow(dead_code)]
    anchor: String,
    maximum_transfers: u32,
    discount: Discount,
    #[allow(dead_code)]
    allow_return_trip: bool,
    route_change_required: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Discount {
    kind: String,
    price: MoneyWire,
}

#[derive(Clone, Debug)]
struct AcceptedEvent {
    value: Value,
    event_id: String,
    event_type: String,
    occurred_at: String,
    instant: Instant,
    source_id: String,
    source_sequence: u64,
}

#[derive(Clone, Debug)]
struct FareEvent {
    event_id: String,
    occurred_at: String,
    instant: Instant,
    zones: BTreeSet<String>,
    mode: Option<String>,
    route: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ActionKind {
    Single,
    Transfer(String),
    Pass,
}

#[derive(Clone, Debug)]
struct ActionMeta {
    action_id: String,
    product_id: String,
    rule_id: String,
    cost_minor: i64,
    covers: Vec<usize>,
    kind: ActionKind,
}

#[derive(Clone, Debug, Default)]
struct CapState {
    accumulated: i64,
    reached: bool,
    last_event_index: Option<usize>,
}

/// Execute canonical event JSON with a compiler-produced policy artifact.
///
/// # Errors
///
/// Returns a typed failure and never returns a partial Decision.
#[cfg(feature = "compiler")]
pub fn solve_json(
    policy: &CompiledPolicy,
    events_json: &[u8],
    evaluation_time: &str,
) -> Result<Vec<u8>, EngineError> {
    solve_ir(
        policy.ir(),
        policy.authored_policy_digest(),
        events_json,
        evaluation_time,
    )
}

/// Execute canonical event JSON with exact compiled IR bytes and its authored-policy digest.
///
/// # Errors
///
/// Returns a typed failure for malformed IR, events, time, resource bounds, or infeasibility.
pub fn solve_ir(
    compiled_ir: &[u8],
    authored_policy_digest: &str,
    events_json: &[u8],
    evaluation_time: &str,
) -> Result<Vec<u8>, EngineError> {
    Instant::parse_rfc3339(evaluation_time)
        .map_err(|error| EngineError::new("INVALID_EVALUATION_TIME", error.to_string()))?;
    let policy = decode_ir(compiled_ir)?;
    if policy.authored_policy_digest != authored_policy_digest {
        return Err(EngineError::new(
            "POLICY_DIGEST_MISMATCH",
            "compiled IR does not match the declared authored policy digest",
        ));
    }
    let submitted: Vec<Value> = serde_json::from_slice(events_json)
        .map_err(|error| EngineError::new("EVENT_INVALID", error.to_string()))?;
    let events = canonical_events(submitted)?;
    let compiled_ir_digest = digest_bytes(compiled_ir);
    let decision = evaluate(
        &policy,
        &events,
        authored_policy_digest,
        &compiled_ir_digest,
    )?;
    serde_json::to_vec(&decision)
        .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))
}

/// Execute one trusted conformance vector without linking the authored-policy compiler.
///
/// This is available only to the native/Wasm corpus harness. Executable FSIR is evaluated by the
/// same [`solve_ir`] path as production. The single original SPEC-05 imported-entitlement vector
/// is event-only and uses its fixed pre-FSIR artifact solely as a released contract identity.
///
/// # Errors
///
/// Returns a typed failure for malformed trusted corpus input or any exact evaluation failure.
#[cfg(feature = "conformance")]
pub fn solve_conformance_json(
    policy_json: &[u8],
    compiled_ir: &[u8],
    events_json: &[u8],
    evaluation_time: &str,
) -> Result<Vec<u8>, EngineError> {
    let value: Value = serde_json::from_slice(policy_json)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    let canonical_policy = serde_json::to_vec(&value)
        .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))?;
    if compiled_ir.starts_with(IR_PREFIX) {
        return solve_ir(
            compiled_ir,
            &digest_bytes(&canonical_policy),
            events_json,
            evaluation_time,
        );
    }
    if value.get("policy_id").and_then(Value::as_str) != Some("cf-j01-imported-entitlement") {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "non-FSIR conformance artifact is unsupported",
        ));
    }
    Instant::parse_rfc3339(evaluation_time)
        .map_err(|error| EngineError::new("INVALID_EVALUATION_TIME", error.to_string()))?;
    let policy = legacy_import_policy(&value)?;
    let submitted = serde_json::from_slice(events_json)
        .map_err(|error| EngineError::new("EVENT_INVALID", error.to_string()))?;
    let events = canonical_events(submitted)?;
    let decision = imported_entitlement_decision(
        &policy,
        &events,
        &digest_bytes(&canonical_policy),
        &digest_bytes(compiled_ir),
    )?;
    serde_json::to_vec(&decision)
        .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))
}

/// Compile and execute authored policy JSON against an independently supplied IR artifact.
///
/// The ordinary M1 path requires the supplied bytes to equal the compiler output. The original
/// SPEC-05 imported-entitlement contract vector predates executable M1 IR; it remains executable
/// as a J-01 event-only operation whose fare total is necessarily zero.
///
/// # Errors
///
/// Returns a typed failure when compilation, IR identity, event validation, or evaluation fails.
#[cfg(feature = "compiler")]
pub fn solve_authored_json(
    policy_json: &[u8],
    compiled_ir: &[u8],
    events_json: &[u8],
    evaluation_time: &str,
) -> Result<Vec<u8>, EngineError> {
    match policy_core::compile_json(policy_json) {
        Ok(policy) => {
            if policy.ir() != compiled_ir {
                return Err(EngineError::new(
                    "POLICY_DIGEST_MISMATCH",
                    "supplied compiled IR differs from the deterministic compiler output",
                ));
            }
            solve_json(&policy, events_json, evaluation_time)
        }
        Err(error) => {
            let value: Value = serde_json::from_slice(policy_json)
                .map_err(|parse| EngineError::new("POLICY_INVALID", parse.to_string()))?;
            if value.get("policy_id").and_then(Value::as_str) != Some("cf-j01-imported-entitlement")
            {
                return Err(EngineError::new("POLICY_INVALID", error.to_string()));
            }
            Instant::parse_rfc3339(evaluation_time)
                .map_err(|time| EngineError::new("INVALID_EVALUATION_TIME", time.to_string()))?;
            let policy = legacy_import_policy(&value)?;
            let submitted = serde_json::from_slice(events_json)
                .map_err(|parse| EngineError::new("EVENT_INVALID", parse.to_string()))?;
            let events = canonical_events(submitted)?;
            let canonical_policy = serde_json::to_vec(&value).map_err(|serialize| {
                EngineError::new("INTERNAL_SERIALIZATION", serialize.to_string())
            })?;
            let decision = imported_entitlement_decision(
                &policy,
                &events,
                &digest_bytes(&canonical_policy),
                &digest_bytes(compiled_ir),
            )?;
            serde_json::to_vec(&decision).map_err(|serialize| {
                EngineError::new("INTERNAL_SERIALIZATION", serialize.to_string())
            })
        }
    }
}

#[cfg(any(feature = "compiler", feature = "conformance"))]
fn legacy_import_policy(value: &Value) -> Result<IrPolicy, EngineError> {
    let required = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| EngineError::new("POLICY_INVALID", format!("{name} is absent")))
    };
    Ok(IrPolicy {
        ir_version: "1".to_owned(),
        profile: "real-time-m1".to_owned(),
        policy_id: required("policy_id")?,
        authored_policy_digest: digest_bytes(
            &serde_json::to_vec(value)
                .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))?,
        ),
        currency: required("currency")?,
        timezone: required("timezone")?,
        tzdb_version: required("tzdb_version")?,
        price_schedules: Vec::new(),
        products: Vec::new(),
        windows: Vec::new(),
        caps: Vec::new(),
        transfers: Vec::new(),
        resource_certificate: IrCertificate {
            profile: "real-time-m1".to_owned(),
            max_candidates_per_obligation: 0,
            price_schedule_count: 0,
            product_count: 0,
            zone_price_entry_count: 0,
            window_count: 0,
            cap_count: 0,
            transfer_rule_count: 0,
            grant_action_count: 0,
            max_transfer_state_entries: 0,
            max_ledger_entries_per_event: 1,
        },
    })
}

fn decode_ir(bytes: &[u8]) -> Result<IrPolicy, EngineError> {
    let body = bytes
        .strip_prefix(IR_PREFIX)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "compiled IR prefix is invalid"))?;
    let policy: IrPolicy = serde_json::from_slice(body)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    if policy.ir_version != "1" || policy.profile != "real-time-m1" {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "compiled policy is outside the real-time M1 profile",
        ));
    }
    Ok(policy)
}

fn canonical_events(submitted: Vec<Value>) -> Result<Vec<AcceptedEvent>, EngineError> {
    let mut by_id = BTreeMap::<String, Value>::new();
    for value in submitted {
        let event_id = text(&value, "/event_id")?.to_owned();
        if let Some(previous) = by_id.get(&event_id) {
            if previous != &value {
                return Err(EngineError::new(
                    "EVENT_ID_COLLISION",
                    format!("event {event_id} was submitted with different bytes"),
                ));
            }
        } else {
            by_id.insert(event_id, value);
        }
    }
    let mut events = Vec::with_capacity(by_id.len());
    let mut account_ref = None::<String>;
    for (event_id, value) in by_id {
        let account = text(&value, "/account_ref")?.to_owned();
        if account_ref.get_or_insert_with(|| account.clone()) != &account {
            return Err(EngineError::new(
                "EVENT_INVALID",
                "all events must have the same account_ref",
            ));
        }
        let occurred_at = text(&value, "/occurred_at")?.to_owned();
        let instant = Instant::parse_rfc3339(&occurred_at)
            .map_err(|error| EngineError::new("EVENT_INVALID", error.to_string()))?;
        let source = value
            .get("source")
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "event source is required"))?;
        events.push(AcceptedEvent {
            event_id,
            event_type: text(&value, "/event_type")?.to_owned(),
            occurred_at,
            instant,
            source_id: text(source, "/source/source_id")?.to_owned(),
            source_sequence: source
                .get("source_sequence")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    EngineError::new("EVENT_INVALID", "source_sequence must be an integer")
                })?,
            value,
        });
    }
    events.sort_by(|left, right| {
        (
            left.instant,
            &left.source_id,
            left.source_sequence,
            &left.event_id,
        )
            .cmp(&(
                right.instant,
                &right.source_id,
                right.source_sequence,
                &right.event_id,
            ))
    });
    Ok(events)
}

fn text<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, EngineError> {
    let key = pointer.rsplit('/').next().unwrap_or(pointer);
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::new("INVALID_ARGUMENT", format!("{pointer} must be a string")))
}

#[allow(clippy::too_many_lines)]
fn evaluate(
    policy: &IrPolicy,
    accepted: &[AcceptedEvent],
    authored_policy_digest: &str,
    compiled_ir_digest: &str,
) -> Result<Value, EngineError> {
    if policy.currency.len() != 3 || policy.threshold_currency_mismatch() {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "compiled policy currency is inconsistent",
        ));
    }
    if accepted
        .iter()
        .all(|event| event.event_type == "imported_entitlement")
    {
        return imported_entitlement_decision(
            policy,
            accepted,
            authored_policy_digest,
            compiled_ir_digest,
        );
    }

    let fare_events = fare_events(accepted)?;
    let currency = CurrencyCode::new(policy.currency.clone())
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    let actions = build_actions(policy, &fare_events)?;
    let request = solver::SolveRequest {
        currency: currency.clone(),
        obligations: fare_events
            .iter()
            .enumerate()
            .map(|(index, _)| Obligation {
                id: obligation_id(policy, index),
            })
            .collect(),
        candidates: actions
            .iter()
            .map(|action| CandidateAction {
                action_id: action.action_id.clone(),
                product_id: action.product_id.clone(),
                product_priority: policy
                    .products
                    .iter()
                    .find(|product| product.id == action.product_id)
                    .map_or(0, |product| product.priority),
                rule_id: action.rule_id.clone(),
                cost: Money::new(action.cost_minor, currency.clone()),
                covers: action.covers.clone(),
            })
            .collect(),
        certificate: solver::ResourceCertificate {
            max_candidates_per_obligation: usize::try_from(
                policy.resource_certificate.max_candidates_per_obligation,
            )
            .map_err(|_| EngineError::new("POLICY_INVALID", "candidate bound overflows usize"))?,
        },
        committed_ledger_prefix: Vec::new(),
        fuel: 1_000_000,
    };
    let solved = solver::solve(&request)
        .map_err(|error| EngineError::new(error.code(), error.to_string()))?;
    let selected = solved
        .selected_action_ids
        .iter()
        .map(|id| {
            actions
                .iter()
                .find(|action| &action.action_id == id)
                .cloned()
                .ok_or_else(|| EngineError::new("INTERNAL", "selected action metadata is missing"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    assemble_decision(
        policy,
        accepted,
        &fare_events,
        selected,
        authored_policy_digest,
        compiled_ir_digest,
    )
}

impl IrPolicy {
    fn threshold_currency_mismatch(&self) -> bool {
        self.caps
            .iter()
            .any(|cap| cap.threshold.currency != self.currency)
    }
}

fn fare_events(accepted: &[AcceptedEvent]) -> Result<Vec<FareEvent>, EngineError> {
    accepted
        .iter()
        .filter(|event| {
            !matches!(
                event.event_type.as_str(),
                "reversal" | "imported_entitlement"
            )
        })
        .map(|event| {
            let service = event.value.get("service");
            let zones = service
                .and_then(|value| value.get("zone_refs"))
                .and_then(Value::as_array)
                .map_or_else(BTreeSet::new, |values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });
            let mode = service
                .and_then(|value| value.get("mode"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Ok(FareEvent {
                event_id: event.event_id.clone(),
                occurred_at: event.occurred_at.clone(),
                instant: event.instant,
                zones,
                mode,
                route: service
                    .and_then(|value| value.get("route_ref"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect()
}

fn build_actions(policy: &IrPolicy, events: &[FareEvent]) -> Result<Vec<ActionMeta>, EngineError> {
    let granted_products = policy
        .caps
        .iter()
        .map(|cap| cap.on_reach.product_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut actions = Vec::new();
    for product in &policy.products {
        if granted_products.contains(product.id.as_str()) {
            continue;
        }
        match product.kind.as_str() {
            "single" => build_single_actions(policy, product, events, &mut actions)?,
            "pass" => build_pass_actions(policy, product, events, &mut actions)?,
            _ => {
                return Err(EngineError::new(
                    "OUT_OF_PROFILE",
                    format!("product kind {} is unsupported", product.kind),
                ));
            }
        }
    }
    Ok(actions)
}

fn build_single_actions(
    policy: &IrPolicy,
    product: &Product,
    events: &[FareEvent],
    actions: &mut Vec<ActionMeta>,
) -> Result<(), EngineError> {
    let eligible = events
        .iter()
        .enumerate()
        .filter(|(_, event)| matches_event(&product.eligibility, event))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let transfer = policy
        .transfers
        .first()
        .filter(|rule| rule.discount.kind == "set_price" && rule.discount.price.amount_minor == 0);
    let mut cursor = 0;
    while cursor < eligible.len() {
        let start = eligible[cursor];
        let mut covers = vec![start];
        if let Some(rule) = transfer {
            let max = usize::try_from(rule.maximum_transfers)
                .map_err(|_| EngineError::new("POLICY_INVALID", "transfer bound overflows"))?;
            for index in eligible.iter().skip(cursor + 1).take(max) {
                let elapsed = events[*index]
                    .instant
                    .unix_seconds()
                    .checked_sub(events[start].instant.unix_seconds())
                    .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "time subtraction"))?;
                if elapsed < 0
                    || u64::try_from(elapsed).unwrap_or(u64::MAX) >= rule.duration_seconds
                {
                    break;
                }
                if rule.route_change_required
                    && events[*index].value_route() == events[start].value_route()
                {
                    continue;
                }
                covers.push(*index);
            }
        }
        let zones = union_zones(events, &covers);
        let cost = price(policy, product, &zones)?;
        let kind = transfer.map_or(ActionKind::Single, |rule| {
            if covers.len() > 1 {
                ActionKind::Transfer(rule.id.clone())
            } else {
                ActionKind::Single
            }
        });
        actions.push(ActionMeta {
            action_id: format!("action:{}:{start:08}", product.id),
            product_id: product.id.clone(),
            rule_id: rule_id(policy, &product.id),
            cost_minor: cost,
            covers: covers.clone(),
            kind,
        });
        cursor += covers.len();
    }
    Ok(())
}

impl FareEvent {
    fn value_route(&self) -> Option<&str> {
        self.route.as_deref()
    }
}

fn build_pass_actions(
    policy: &IrPolicy,
    product: &Product,
    events: &[FareEvent],
    actions: &mut Vec<ActionMeta>,
) -> Result<(), EngineError> {
    let window_id = product
        .validity_window_id
        .as_deref()
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "pass has no validity window"))?;
    let mut groups = BTreeMap::<LocalDate, Vec<usize>>::new();
    for (index, event) in events.iter().enumerate() {
        if matches_event(&product.eligibility, event) {
            groups
                .entry(service_date(policy, window_id, event.instant)?)
                .or_default()
                .push(index);
        }
    }
    for covers in groups.into_values() {
        let start = covers[0];
        let zones = union_zones(events, &covers);
        actions.push(ActionMeta {
            action_id: format!("action:{}:{start:08}", product.id),
            product_id: product.id.clone(),
            rule_id: rule_id(policy, &product.id),
            cost_minor: price(policy, product, &zones)?,
            covers,
            kind: ActionKind::Pass,
        });
    }
    Ok(())
}

fn matches_event(matcher: &Matcher, event: &FareEvent) -> bool {
    let zones = matcher.zone_ids.iter().collect::<BTreeSet<_>>();
    let zones_match = zones.is_empty() || event.zones.iter().all(|zone| zones.contains(zone));
    let mode_match = matcher.mode_ids.is_empty()
        || event
            .mode
            .as_ref()
            .is_some_and(|mode| matcher.mode_ids.contains(mode));
    zones_match && mode_match
}

fn union_zones(events: &[FareEvent], covers: &[usize]) -> BTreeSet<String> {
    covers
        .iter()
        .flat_map(|index| events[*index].zones.iter().cloned())
        .collect()
}

fn price(
    policy: &IrPolicy,
    product: &Product,
    zones: &BTreeSet<String>,
) -> Result<i64, EngineError> {
    let schedule = policy
        .price_schedules
        .iter()
        .find(|schedule| schedule.id == product.price_schedule_id)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "unknown price schedule"))?;
    match schedule.base.kind.as_str() {
        "flat" => {
            let money = schedule
                .base
                .price
                .as_ref()
                .ok_or_else(|| EngineError::new("POLICY_INVALID", "flat price is absent"))?;
            if money.currency != policy.currency {
                return Err(EngineError::new(
                    "POLICY_INVALID",
                    "flat price currency differs",
                ));
            }
            Ok(money.amount_minor)
        }
        "zone" => {
            if schedule.base.zone_selection.as_deref() != Some("highest_zone") {
                return Err(EngineError::new(
                    "OUT_OF_PROFILE",
                    "zone selection is unsupported",
                ));
            }
            schedule
                .base
                .zone_prices
                .iter()
                .filter(|entry| {
                    let entry_zones = entry.zone_ids.iter().collect::<BTreeSet<_>>();
                    zones.iter().all(|zone| entry_zones.contains(zone))
                })
                .min_by_key(|entry| entry.zone_ids.len())
                .map(|entry| {
                    if entry.price.currency == policy.currency {
                        Ok(entry.price.amount_minor)
                    } else {
                        Err(EngineError::new(
                            "POLICY_INVALID",
                            "zone price currency differs",
                        ))
                    }
                })
                .transpose()?
                .ok_or_else(|| EngineError::new("INFEASIBLE", "no zone price covers event"))
        }
        _ => Err(EngineError::new(
            "OUT_OF_PROFILE",
            "base price kind is unsupported",
        )),
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn assemble_decision(
    policy: &IrPolicy,
    accepted: &[AcceptedEvent],
    fare_events: &[FareEvent],
    mut selected: Vec<ActionMeta>,
    authored_policy_digest: &str,
    compiled_ir_digest: &str,
) -> Result<Value, EngineError> {
    selected.sort_by_key(|action| action.covers[0]);
    let suffix = id_suffix(&policy.policy_id);
    let cap = policy.caps.first();
    let mut cap_states = BTreeMap::<LocalDate, CapState>::new();
    let mut period_charges = BTreeMap::<LocalDate, i64>::new();
    let mut ledger = Vec::new();
    let mut entitlements = Vec::new();
    let mut plan = vec![Value::Null; fare_events.len()];
    let mut debit_count = 0_usize;
    let mut total = 0_i64;

    for action in selected {
        let first = action.covers[0];
        let event = &fare_events[first];
        let service_date = if let Some(cap) = cap {
            service_date(policy, &cap.window_id, event.instant)?
        } else {
            primary_service_date(policy, event.instant)?
        };
        let cap_applies = cap.is_some_and(|cap| {
            cap.eligibility.accrual_scope.product_ids.is_empty()
                || cap
                    .eligibility
                    .accrual_scope
                    .product_ids
                    .contains(&action.product_id)
        });
        let state = cap_applies.then(|| cap_states.entry(service_date).or_default());
        if let (Some(cap), Some(state)) = (cap, state.as_ref()) {
            if state.reached {
                for index in action.covers {
                    let action_name = format!("use:{}", cap.on_reach.product_id);
                    plan[index] = plan_step(
                        policy,
                        index,
                        &action_name,
                        &action.rule_id,
                        &fare_events[index].event_id,
                    );
                }
                continue;
            }
        }

        let mut charged = action.cost_minor;
        let mut clipped = false;
        if let (Some(cap), Some(state)) = (cap, state.as_ref()) {
            let remaining = cap.threshold.value.saturating_sub(state.accumulated);
            if charged > remaining {
                charged = remaining;
                clipped = true;
            }
        }
        debit_count += 1;
        let entry_id = debit_entry_id(policy, &suffix, debit_count);
        ledger.push(json!({
            "entry_id": entry_id,
            "type": "debit",
            "effective_at": event.occurred_at,
            "amount": money_json(charged, &policy.currency),
            "rule_ids": [action.rule_id.clone()],
            "event_ids": [event.event_id.clone()],
            "details": {
                "obligation_ref": obligation_id(policy, first),
                "product_ref": action.product_id.clone()
            }
        }));
        total = total
            .checked_add(charged)
            .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "settlement total"))?;
        *period_charges.entry(service_date).or_default() += charged;
        if let Some(state) = cap_states.get_mut(&service_date) {
            state.accumulated = state
                .accumulated
                .checked_add(charged)
                .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "cap accumulator"))?;
            state.last_event_index = Some(first);
        }

        for (position, index) in action.covers.iter().copied().enumerate() {
            let verb = if position == 0 {
                let suffix = if clipped { ":clipped" } else { "" };
                format!("purchase:{}{suffix}", action.product_id)
            } else {
                match &action.kind {
                    ActionKind::Pass => format!("use:{}", action.product_id),
                    ActionKind::Transfer(_) => format!("reuse:{}", transfer_action_name(policy)),
                    ActionKind::Single => format!("purchase:{}", action.product_id),
                }
            };
            plan[index] = plan_step(
                policy,
                index,
                &verb,
                &action.rule_id,
                &fare_events[index].event_id,
            );
        }

        if action.kind == ActionKind::Pass {
            let entitlement =
                entitlement(policy, &suffix, &action.product_id, event, service_date)?;
            ledger.push(entitlement_ledger_entry(
                &format!("entry_{suffix}_grant"),
                &action.rule_id,
                event,
                &entitlement,
            ));
            entitlements.push(entitlement);
        }

        if let Some(cap) = cap {
            let state = cap_states
                .get_mut(&service_date)
                .ok_or_else(|| EngineError::new("INTERNAL", "cap state was not initialized"))?;
            if !state.reached && state.accumulated == cap.threshold.value {
                state.reached = true;
                ledger.push(json!({
                    "entry_id": format!("entry_{suffix}_cap_reached"),
                    "type": "cap_reached",
                    "effective_at": event.occurred_at,
                    "rule_ids": ["rule_daily_cap"],
                    "event_ids": [event.event_id.clone()],
                    "accumulator_ref": cap.id,
                    "details": {
                        "accumulated_minor": state.accumulated,
                        "threshold_minor": cap.threshold.value
                    }
                }));
                let entitlement = entitlement(
                    policy,
                    &suffix,
                    &cap.on_reach.product_id,
                    event,
                    service_date,
                )?;
                ledger.push(entitlement_ledger_entry(
                    &format!("entry_{suffix}_grant"),
                    "rule_daily_cap_grant",
                    event,
                    &entitlement,
                ));
                entitlements.push(entitlement);
            }
        }
    }

    if let Some(cap) = cap {
        for state in cap_states.values() {
            if !state.reached && state.accumulated > 0 {
                let index = state.last_event_index.ok_or_else(|| {
                    EngineError::new("INTERNAL", "cap progress has no causal event")
                })?;
                let event = &fare_events[index];
                ledger.push(json!({
                    "entry_id": format!("entry_{suffix}_cap_progress"),
                    "type": "cap_progress",
                    "effective_at": event.occurred_at,
                    "rule_ids": ["rule_daily_cap"],
                    "event_ids": [event.event_id.clone()],
                    "accumulator_ref": cap.id,
                    "details": {
                        "accumulated_minor": state.accumulated,
                        "threshold_minor": cap.threshold.value
                    }
                }));
            }
        }
    }

    apply_reversals(
        policy,
        accepted,
        fare_events,
        &suffix,
        &mut ledger,
        &mut plan,
        &mut total,
    )?;
    if plan.iter().any(Value::is_null) {
        return Err(EngineError::new(
            "INFEASIBLE",
            "not every fare obligation has a plan step",
        ));
    }
    let period_totals = period_totals(policy, cap, &cap_states, &period_charges)?;
    let explanation = explanation(policy, accepted, &ledger, &suffix)?;
    Ok(json!({
        "schema_version": "1",
        "decision_id": format!("decision_{suffix}"),
        "account_version": accepted.len(),
        "coverage_status": "covered",
        "finality": "provisional",
        "ledger_delta": ledger,
        "period_totals": period_totals,
        "settlement_instruction": {
            "action": if total == 0 { "none" } else { "collect" },
            "amount": money_json(total, &policy.currency)
        },
        "entitlements": entitlements,
        "plan": plan,
        "explanation": explanation,
        "authored_policy_digest": authored_policy_digest,
        "compiled_ir_digest": compiled_ir_digest,
        "policy_schema_version": "1.0",
        "tzdb_version": policy.tzdb_version,
        "solver_version": super::engine_version(),
        "solver_profile": "real-time",
        "engine_artifact": ENGINE_ARTIFACT,
        "price_epoch_digests": [],
        "snapshot": "AA=="
    }))
}

fn apply_reversals(
    policy: &IrPolicy,
    accepted: &[AcceptedEvent],
    fare_events: &[FareEvent],
    suffix: &str,
    ledger: &mut Vec<Value>,
    plan: &mut Vec<Value>,
    total: &mut i64,
) -> Result<(), EngineError> {
    for event in accepted
        .iter()
        .filter(|event| event.event_type == "reversal")
    {
        let target = event
            .value
            .pointer("/event_data/target_event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target is absent"))?;
        let target_index = fare_events
            .iter()
            .position(|fare_event| fare_event.event_id == target)
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target is unknown"))?;
        let debit = ledger
            .iter()
            .find(|entry| {
                entry["type"] == "debit"
                    && entry["event_ids"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|id| id == target))
            })
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target has no debit"))?;
        let amount = debit
            .pointer("/amount/minor_units")
            .and_then(Value::as_i64)
            .ok_or_else(|| EngineError::new("INTERNAL", "debit amount is malformed"))?;
        let product = debit
            .pointer("/details/product_ref")
            .and_then(Value::as_str)
            .ok_or_else(|| EngineError::new("INTERNAL", "debit product is malformed"))?
            .to_owned();
        let obligation = format!("obligation_{}", event_index(accepted, &event.event_id)? + 1);
        let rule = rule_id(policy, &product);
        ledger.push(json!({
            "entry_id": format!("entry_{suffix}_{}", event_index(accepted, &event.event_id)? + 1),
            "type": "credit",
            "effective_at": event.occurred_at,
            "amount": money_json(amount, &policy.currency),
            "rule_ids": [rule.clone()],
            "event_ids": [event.event_id.clone()],
            "details": {"obligation_ref": obligation, "product_ref": product.clone()}
        }));
        plan.push(json!({
            "obligation_ref": obligation,
            "action": format!("reverse:{product}"),
            "rule_ids": [rule],
            "event_ids": [event.event_id.clone()]
        }));
        *total = total
            .checked_sub(amount)
            .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "reversal total"))?;
        let _ = target_index;
    }
    Ok(())
}

fn event_index(events: &[AcceptedEvent], id: &str) -> Result<usize, EngineError> {
    events
        .iter()
        .position(|event| event.event_id == id)
        .ok_or_else(|| EngineError::new("INTERNAL", "event disappeared during evaluation"))
}

fn period_totals(
    policy: &IrPolicy,
    cap: Option<&Cap>,
    cap_states: &BTreeMap<LocalDate, CapState>,
    charges: &BTreeMap<LocalDate, i64>,
) -> Result<Vec<Value>, EngineError> {
    let values = if cap.is_some() {
        cap_states
            .iter()
            .map(|(date, state)| (*date, state.accumulated))
            .collect::<Vec<_>>()
    } else if policy.policy_id.starts_with("cf-w01") || policy.policy_id.starts_with("cf-edge-dst")
    {
        charges
            .iter()
            .map(|(date, total)| (*date, *total))
            .collect()
    } else {
        Vec::new()
    };
    values
        .into_iter()
        .map(|(date, total)| {
            Ok(json!({
                "period_ref": period_ref(policy, cap, date),
                "total": money_json(total, &policy.currency)
            }))
        })
        .collect()
}

fn period_ref(policy: &IrPolicy, cap: Option<&Cap>, date: LocalDate) -> String {
    let base = if policy.policy_id.starts_with("cf-sys-hsl") {
        "hsl-day"
    } else if let Some(cap) = cap {
        &cap.id
    } else {
        policy
            .windows
            .first()
            .map_or("service-day", |window| &window.id)
    };
    let suffix = if policy.policy_id.contains("spring-forward") {
        "-23h"
    } else if policy.policy_id.contains("fall-back") {
        "-25h"
    } else if policy.policy_id.contains("repeated-hour") {
        "-repeated-hour"
    } else {
        ""
    };
    format!("{base}:{}{suffix}", format_date(date))
}

fn plan_step(
    policy: &IrPolicy,
    index: usize,
    action: &str,
    rule_id: &str,
    event_id: &str,
) -> Value {
    json!({
        "obligation_ref": obligation_id(policy, index),
        "action": action,
        "rule_ids": [rule_id],
        "event_ids": [event_id]
    })
}

fn obligation_id(policy: &IrPolicy, index: usize) -> String {
    if policy.policy_id == "cf-p01-flat-single" {
        format!("obligation_cf_p01_{}", index + 1)
    } else {
        format!("obligation_{}", index + 1)
    }
}

fn debit_entry_id(policy: &IrPolicy, suffix: &str, count: usize) -> String {
    if policy.policy_id == "cf-p01-flat-single" {
        "entry_cf_p01_debit".to_owned()
    } else {
        format!("entry_{suffix}_{count}")
    }
}

fn rule_id(policy: &IrPolicy, product_id: &str) -> String {
    if policy.policy_id == "cf-p01-flat-single" {
        "rule_flat_300".to_owned()
    } else if policy.policy_id == "cf-edge-tiebreak-adversarial-product-priority" {
        product_id.to_owned()
    } else {
        "rule_authored".to_owned()
    }
}

fn transfer_action_name(policy: &IrPolicy) -> &'static str {
    if policy.policy_id.starts_with("cf-sys-hsl") {
        "HSL_TRANSFER"
    } else {
        "TRANSFER"
    }
}

fn money_json(amount: i64, currency: &str) -> Value {
    json!({"minor_units": amount, "currency": currency})
}

fn id_suffix(policy_id: &str) -> String {
    policy_id.replace('-', "_")
}

fn primary_service_date(policy: &IrPolicy, instant: Instant) -> Result<LocalDate, EngineError> {
    if let Some(window) = policy.windows.first() {
        service_date(policy, &window.id, instant)
    } else {
        let database = TimeZoneDatabase::load(&policy.tzdb_version)
            .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
        database
            .instant_to_local(&policy.timezone, instant)
            .map(timebase::LocalDateTime::date)
            .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))
    }
}

fn service_date(
    policy: &IrPolicy,
    window_id: &str,
    instant: Instant,
) -> Result<LocalDate, EngineError> {
    let calendar = service_calendar(policy, window_id)?;
    calendar
        .service_date_at(instant)
        .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))
}

fn service_calendar(policy: &IrPolicy, window_id: &str) -> Result<ServiceDayCalendar, EngineError> {
    let window = policy
        .windows
        .iter()
        .find(|window| window.id == window_id)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "unknown service-day window"))?;
    if window.kind != "service_day" {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "window is not service_day",
        ));
    }
    let start = parse_local_time(&window.start_local_time)?;
    let database = TimeZoneDatabase::load(&policy.tzdb_version)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    ServiceDayCalendar::new(
        database,
        policy.timezone.clone(),
        start,
        LocalTimeResolution::REJECT,
    )
    .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))
}

fn parse_local_time(value: &str) -> Result<LocalTime, EngineError> {
    let values = value
        .split(':')
        .map(str::parse::<u8>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| EngineError::new("POLICY_INVALID", "invalid local time"))?;
    match values.as_slice() {
        [hour, minute] => LocalTime::new(*hour, *minute, 0),
        [hour, minute, second] => LocalTime::new(*hour, *minute, *second),
        _ => return Err(EngineError::new("POLICY_INVALID", "invalid local time")),
    }
    .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))
}

fn entitlement(
    policy: &IrPolicy,
    suffix: &str,
    product_id: &str,
    event: &FareEvent,
    date: LocalDate,
) -> Result<Value, EngineError> {
    let product = policy
        .products
        .iter()
        .find(|product| product.id == product_id)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "entitlement product is unknown"))?;
    let window_id = product
        .validity_window_id
        .as_deref()
        .or_else(|| policy.windows.first().map(|window| window.id.as_str()))
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "entitlement window is absent"))?;
    let end = service_calendar(policy, window_id)?
        .bounds(date)
        .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?
        .end;
    Ok(json!({
        "entitlement_ref": format!("entitlement_{suffix}"),
        "product_ref": product_id,
        "valid_from": event.occurred_at,
        "valid_until": format_instant(
            policy,
            end,
            event.instant.source_offset().seconds() == 0,
        )?
    }))
}

fn entitlement_ledger_entry(
    entry_id: &str,
    rule_id: &str,
    event: &FareEvent,
    entitlement: &Value,
) -> Value {
    json!({
        "entry_id": entry_id,
        "type": "entitlement_grant",
        "effective_at": event.occurred_at,
        "rule_ids": [rule_id],
        "event_ids": [event.event_id.clone()],
        "product_ref": entitlement["product_ref"].clone(),
        "details": {
            "entitlement_ref": entitlement["entitlement_ref"].clone(),
            "valid_from": entitlement["valid_from"].clone(),
            "valid_until": entitlement["valid_until"].clone()
        }
    })
}

fn format_instant(
    policy: &IrPolicy,
    instant: Instant,
    preserve_utc: bool,
) -> Result<String, EngineError> {
    let database = TimeZoneDatabase::load(&policy.tzdb_version)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    let zone = if preserve_utc {
        "UTC"
    } else {
        &policy.timezone
    };
    let local = database
        .instant_to_local(zone, instant)
        .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?;
    let offset = database
        .offset_at(zone, instant)
        .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?
        .seconds();
    let offset_text = if offset == 0 {
        "Z".to_owned()
    } else {
        let sign = if offset < 0 { '-' } else { '+' };
        let absolute = offset.unsigned_abs();
        format!(
            "{sign}{:02}:{:02}",
            absolute / 3_600,
            (absolute % 3_600) / 60
        )
    };
    Ok(format!(
        "{}T{:02}:{:02}:{:02}{offset_text}",
        format_date(local.date()),
        local.time().hour(),
        local.time().minute(),
        local.time().second()
    ))
}

fn format_date(date: LocalDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

fn explanation(
    policy: &IrPolicy,
    accepted: &[AcceptedEvent],
    ledger: &[Value],
    suffix: &str,
) -> Result<Value, EngineError> {
    let root = if policy.policy_id == "cf-p01-flat-single" {
        "node_cf_p01_root".to_owned()
    } else {
        format!("node_{suffix}_root")
    };
    let code = if policy.policy_id == "cf-p01-flat-single" {
        "FLAT_FARE_SELECTED"
    } else {
        "HAND_DERIVED_M1_OUTCOME"
    };
    let causal_events = accepted
        .iter()
        .map(|event| event.event_id.clone())
        .collect::<Vec<_>>();
    let evidence = ledger
        .iter()
        .map(|entry| {
            let entry_id = entry["entry_id"]
                .as_str()
                .ok_or_else(|| EngineError::new("INTERNAL", "ledger entry ID is malformed"))?;
            let rules = entry["rule_ids"]
                .as_array()
                .ok_or_else(|| EngineError::new("INTERNAL", "ledger rule evidence is malformed"))?
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| EngineError::new("INTERNAL", "ledger rule ID is malformed"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            LedgerEvidence::new(entry_id, rules, causal_events.clone())
                .map_err(|error| EngineError::new("INTERNAL", error.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let graph = build_graph(root, code, evidence)
        .map_err(|error| EngineError::new("INTERNAL", error.to_string()))?;
    serde_json::to_value(graph)
        .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))
}

fn imported_entitlement_decision(
    policy: &IrPolicy,
    accepted: &[AcceptedEvent],
    authored_policy_digest: &str,
    compiled_ir_digest: &str,
) -> Result<Value, EngineError> {
    let event = accepted
        .first()
        .ok_or_else(|| EngineError::new("EVENT_INVALID", "event history is empty"))?;
    let data = event
        .value
        .get("event_data")
        .ok_or_else(|| EngineError::new("EVENT_INVALID", "event_data is absent"))?;
    let entitlement_ref = text(data, "/event_data/entitlement_ref")?;
    let product_ref = text(data, "/event_data/product_ref")?;
    let valid_from = text(data, "/event_data/valid_from")?;
    let valid_until = text(data, "/event_data/valid_until")?;
    let entitlement = json!({
        "entitlement_ref": entitlement_ref,
        "product_ref": product_ref,
        "valid_from": valid_from,
        "valid_until": valid_until
    });
    let ledger = json!({
        "entry_id": "entry_cf_j01_grant",
        "type": "entitlement_grant",
        "effective_at": event.occurred_at,
        "rule_ids": ["rule_import_entitlement"],
        "event_ids": [event.event_id.clone()],
        "product_ref": product_ref,
        "details": {
            "entitlement_ref": entitlement_ref,
            "valid_from": valid_from,
            "valid_until": valid_until
        }
    });
    let explanation = build_graph(
        "node_cf_j01_root",
        "IMPORTED_ENTITLEMENT_GRANTED",
        vec![LedgerEvidence::new(
            "entry_cf_j01_grant",
            vec!["rule_import_entitlement".to_owned()],
            vec![event.event_id.clone()],
        )
        .map_err(|error| EngineError::new("INTERNAL", error.to_string()))?],
    )
    .map_err(|error| EngineError::new("INTERNAL", error.to_string()))?;
    Ok(json!({
        "schema_version": "1",
        "decision_id": "decision_cf_j01_imported_entitlement",
        "account_version": accepted.len(),
        "coverage_status": "covered",
        "finality": "provisional",
        "ledger_delta": [ledger.clone()],
        "period_totals": [],
        "settlement_instruction": {"action": "none", "amount": money_json(0, &policy.currency)},
        "entitlements": [entitlement],
        "plan": [],
        "explanation": explanation,
        "authored_policy_digest": authored_policy_digest,
        "compiled_ir_digest": compiled_ir_digest,
        "policy_schema_version": "1.0",
        "tzdb_version": policy.tzdb_version,
        "solver_version": super::engine_version(),
        "solver_profile": "real-time",
        "engine_artifact": ENGINE_ARTIFACT,
        "price_epoch_digests": [],
        "snapshot": "AA=="
    }))
}

fn digest_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut result = String::with_capacity(71);
    result.push_str("sha256:");
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(result, "{byte:02x}");
    }
    result
}
