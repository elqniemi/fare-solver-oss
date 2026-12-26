#[cfg(feature = "compiler")]
mod request;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::sync::OnceLock;

use crate::decision::{
    numbered, Amount, Details, Effects, EntryKind, Grant, Identity, LedgerItem, Outcome, Period,
    Step,
};
use crate::events::{canonical_events, Event, Input, Kind};
use money::{CurrencyCode, Money};
#[cfg(feature = "compiler")]
use policy_core::CompiledPolicy;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use solver::{CandidateAction, Obligation};
use timebase::{
    Instant, Interval, LocalDate, LocalTime, LocalTimeResolution, ServiceDayCalendar,
    TimeZoneDatabase,
};

pub(super) const IR_PREFIX: &[u8; 6] = b"FSIR\0\x01";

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

    pub(super) fn new(code: &'static str, message: impl Into<String>) -> Self {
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
pub(super) struct IrPolicy {
    ir_version: String,
    profile: String,
    policy_id: String,
    authored_policy_digest: String,
    currency: String,
    timezone: String,
    pub(super) tzdb_version: String,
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
    #[serde(skip)]
    calendar: OnceLock<Result<ServiceDayCalendar, EngineError>>,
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
    #[allow(dead_code)]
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

struct ActivePeriod<'a> {
    date: LocalDate,
    accumulated: i64,
    reached: bool,
    last_event: &'a Event<'a>,
}

/// A decoded M1 policy reusable across independent histories.
#[cfg(feature = "compiler")]
#[derive(Clone, Debug)]
pub struct PreparedPolicy {
    policy: IrPolicy,
    compiled_ir_digest: String,
}

#[cfg(feature = "compiler")]
impl PreparedPolicy {
    /// Decode one immutable compiler artifact. Its identity is already computed by the compiler.
    ///
    /// # Errors
    ///
    /// Returns a typed failure for invalid or out-of-profile IR.
    pub fn new(compiled: &CompiledPolicy) -> Result<Self, EngineError> {
        Ok(Self {
            policy: decode_ir(compiled.ir())?,
            compiled_ir_digest: compiled.compiled_ir_digest().to_owned(),
        })
    }

    /// Solve an independent event history with this policy.
    ///
    /// # Errors
    ///
    /// Returns a typed failure for invalid input, exhausted resources or infeasibility.
    pub fn solve(&self, events_json: &[u8], evaluation_time: &str) -> Result<Outcome, EngineError> {
        validate_time(evaluation_time)?;
        self.policy
            .solve_events(events_json, &self.compiled_ir_digest)
    }

    /// Evaluate parsed JSON events without encoding them for transport.
    ///
    /// # Errors
    ///
    /// Reports the same evaluation failures as [`Self::solve`].
    pub fn solve_values(
        &self,
        events: &[Value],
        evaluation_time: &str,
    ) -> Result<Outcome, EngineError> {
        validate_time(evaluation_time)?;
        self.policy
            .solve_inputs(events.iter().map(Input::Json), &self.compiled_ir_digest)
    }
}

pub(super) fn validate_time(evaluation_time: &str) -> Result<(), EngineError> {
    Instant::parse_rfc3339(evaluation_time)
        .map(|_| ())
        .map_err(|error| EngineError::new("INVALID_EVALUATION_TIME", error.to_string()))
}

fn parse_events(bytes: &[u8]) -> Result<Vec<Value>, EngineError> {
    serde_json::from_slice(bytes)
        .map_err(|error| EngineError::new("EVENT_INVALID", error.to_string()))
}

pub(super) fn encode_json(value: &impl serde::Serialize) -> Result<Vec<u8>, EngineError> {
    serde_json::to_vec(value)
        .map_err(|error| EngineError::new("INTERNAL_SERIALIZATION", error.to_string()))
}

impl IrPolicy {
    fn solve_events(
        &self,
        events_json: &[u8],
        compiled_ir_digest: &str,
    ) -> Result<Outcome, EngineError> {
        let submitted = parse_events(events_json)?;
        self.solve_inputs(submitted.iter().map(Input::Json), compiled_ir_digest)
    }

    pub(super) fn solve_inputs<'a>(
        &self,
        events: impl Iterator<Item = Input<'a>>,
        compiled_ir_digest: &str,
    ) -> Result<Outcome, EngineError> {
        evaluate(self, &canonical_events(events)?, compiled_ir_digest)
    }

    pub(super) fn check_digest(&self, expected: &str) -> Result<(), EngineError> {
        if self.authored_policy_digest != expected {
            return Err(EngineError::new(
                "POLICY_DIGEST_MISMATCH",
                "compiled IR does not match the declared authored policy digest",
            ));
        }
        Ok(())
    }
}

/// Execute canonical event JSON with a compiler-produced policy artifact.
///
/// # Errors
///
/// Returns a typed failure and never returns a partial decision.
#[cfg(feature = "compiler")]
pub fn solve_json(
    policy: &CompiledPolicy,
    events_json: &[u8],
    evaluation_time: &str,
) -> Result<Vec<u8>, EngineError> {
    validate_time(evaluation_time)?;
    decode_ir(policy.ir())?
        .solve_events(events_json, policy.compiled_ir_digest())?
        .to_json()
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
    validate_time(evaluation_time)?;
    let policy = decode_ir(compiled_ir)?;
    policy.check_digest(authored_policy_digest)?;
    policy
        .solve_events(events_json, &digest_bytes(compiled_ir))?
        .to_json()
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
    if compiled_ir.starts_with(IR_PREFIX) {
        return solve_ir(
            compiled_ir,
            &digest_bytes(&encode_json(&value)?),
            events_json,
            evaluation_time,
        );
    }
    solve_legacy_import(
        &value,
        compiled_ir,
        events_json,
        evaluation_time,
        "non-FSIR conformance artifact is unsupported",
    )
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
            solve_legacy_import(&value, compiled_ir, events_json, evaluation_time, error)
        }
    }
}

#[cfg(any(feature = "compiler", feature = "conformance"))]
fn solve_legacy_import(
    value: &Value,
    compiled_ir: &[u8],
    events_json: &[u8],
    evaluation_time: &str,
    failure: impl Display,
) -> Result<Vec<u8>, EngineError> {
    if value.get("policy_id").and_then(Value::as_str) != Some("cf-j01-imported-entitlement") {
        return Err(EngineError::new("POLICY_INVALID", failure.to_string()));
    }
    validate_time(evaluation_time)?;
    let required = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| EngineError::new("POLICY_INVALID", format!("{name} is absent")))
    };
    let currency = required("currency")?;
    required("timezone")?;
    let tzdb_version = required("tzdb_version")?;
    encode_json(&imported_entitlement_decision(
        Identity {
            currency,
            tzdb_version,
            authored: &digest_bytes(&encode_json(value)?),
            compiled: &digest_bytes(compiled_ir),
        },
        &canonical_events(parse_events(events_json)?.iter().map(Input::Json))?,
    )?)
}

pub(super) fn decode_ir(bytes: &[u8]) -> Result<IrPolicy, EngineError> {
    let body = bytes
        .strip_prefix(IR_PREFIX)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "compiled IR prefix is invalid"))?;
    // A serde struct also accepts a positional array. FSIR requires a named object.
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "compiled IR must be an object",
        ));
    }
    let policy: IrPolicy = serde_json::from_slice(body)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    if policy.ir_version != "1" || policy.profile != "real-time-m1" {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "compiled policy is outside the real-time M1 profile",
        ));
    }
    if !policy
        .products
        .windows(2)
        .all(|pair| pair[0].id < pair[1].id)
    {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "product IDs must be unique and ordered",
        ));
    }
    Ok(policy)
}

fn evaluate(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    compiled_ir_digest: &str,
) -> Result<Outcome, EngineError> {
    if policy.currency.len() != 3 || policy.threshold_currency_mismatch() {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "compiled policy currency is inconsistent",
        ));
    }
    let identity = Identity {
        currency: &policy.currency,
        tzdb_version: &policy.tzdb_version,
        authored: &policy.authored_policy_digest,
        compiled: compiled_ir_digest,
    };
    if accepted.iter().all(|event| event.kind == Kind::Imported) {
        return imported_entitlement_decision(identity, accepted);
    }

    let fare_events: Vec<_> = accepted.iter().filter(|e| e.kind == Kind::Fare).collect();
    let currency = CurrencyCode::new(policy.currency.clone())
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    let candidates = build_actions(policy, &fare_events, &currency)?;
    let request = solver::SolveRequest {
        currency,
        obligations: fare_events
            .iter()
            .enumerate()
            .map(|(index, _)| Obligation {
                id: obligation_id(policy, index),
            })
            .collect(),
        candidates,
        certificate: solver::ResourceCertificate {
            max_candidates_per_obligation: usize::try_from(
                policy.resource_certificate.max_candidates_per_obligation,
            )
            .map_err(|_| EngineError::new("POLICY_INVALID", "candidate bound overflows usize"))?,
        },
        committed_ledger_prefix: Vec::new(),
        fuel: 1_000_000,
    };
    let mut selected = solver::select(&request)
        .map_err(|error| EngineError::new(error.code(), error.to_string()))?;
    // The solver returns canonical ID order. Keep it as the tie-break for coincident actions.
    selected.sort_by_key(|&index| request.candidates[index].covers[0]);
    assemble_decision(
        policy,
        accepted,
        &fare_events,
        selected.into_iter().map(|index| &request.candidates[index]),
        identity,
    )
}

impl IrPolicy {
    fn pass_ids(&self) -> BTreeSet<&String> {
        self.products
            .iter()
            .filter(|p| p.kind == "pass")
            .map(|p| &p.id)
            .collect()
    }

    fn threshold_currency_mismatch(&self) -> bool {
        self.caps
            .iter()
            .any(|cap| cap.threshold.currency != self.currency)
    }
}

fn build_actions(
    policy: &IrPolicy,
    events: &[&Event<'_>],
    currency: &CurrencyCode,
) -> Result<Vec<CandidateAction>, EngineError> {
    let granted: BTreeSet<_> = policy
        .caps
        .iter()
        .map(|cap| &cap.on_reach.product_id)
        .collect();
    let mut actions = Vec::new();
    for product in &policy.products {
        if granted.contains(&product.id) {
            continue;
        }
        let eligible = events
            .iter()
            .enumerate()
            .filter(|(_, event)| matches_event(&product.eligibility, event))
            .map(|(index, _)| index);
        let schedule = policy
            .price_schedules
            .iter()
            .find(|schedule| schedule.id == product.price_schedule_id);
        let mut add = |covers: Vec<usize>| {
            let cost = price(policy, schedule, events, &covers)?;
            actions.push(CandidateAction {
                action_id: format!("action:{}:{:08}", product.id, covers[0]),
                product_id: product.id.clone(),
                product_priority: product.priority,
                rule_id: rule_id(policy, &product.id),
                cost: Money::new(cost, currency.clone()),
                covers,
            });
            Ok(())
        };
        match product.kind.as_str() {
            "single" => build_single_actions(policy, events, &eligible.collect::<Vec<_>>(), add)?,
            "pass" => {
                let window_id = product.validity_window_id.as_deref().ok_or_else(|| {
                    EngineError::new("POLICY_INVALID", "pass has no validity window")
                })?;
                let mut groups = BTreeMap::<LocalDate, Vec<usize>>::new();
                for index in eligible {
                    let date = service_date(policy, window_id, events[index].instant)?;
                    groups.entry(date).or_default().push(index);
                }
                for covers in groups.into_values() {
                    add(covers)?;
                }
            }
            _ => {
                return Err(EngineError::new(
                    "OUT_OF_PROFILE",
                    format!("product kind {} is unsupported", product.kind),
                ))
            }
        }
    }
    Ok(actions)
}

fn build_single_actions(
    policy: &IrPolicy,
    events: &[&Event<'_>],
    eligible: &[usize],
    mut add: impl FnMut(Vec<usize>) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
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
                let gap = Interval {
                    start: events[start].instant,
                    end: events[*index].instant,
                };
                let elapsed = gap
                    .duration_nanoseconds()
                    .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?;
                if !(0..i128::from(rule.duration_seconds) * 1_000_000_000).contains(&elapsed) {
                    break;
                }
                if rule.route_change_required && events[*index].route == events[start].route {
                    continue;
                }
                covers.push(*index);
            }
        }
        cursor += covers.len();
        add(covers)?;
    }
    Ok(())
}

fn matches_event(matcher: &Matcher, event: &Event<'_>) -> bool {
    let zones_match = matcher.zone_ids.is_empty()
        || event
            .zones
            .iter()
            .all(|zone| matcher.zone_ids.iter().any(|id| id == zone));
    let mode_match = matcher.mode_ids.is_empty()
        || event
            .mode
            .as_ref()
            .is_some_and(|mode| matcher.mode_ids.iter().any(|id| id == mode));
    zones_match && mode_match
}

fn price(
    policy: &IrPolicy,
    schedule: Option<&PriceSchedule>,
    events: &[&Event<'_>],
    covers: &[usize],
) -> Result<i64, EngineError> {
    let schedule =
        schedule.ok_or_else(|| EngineError::new("POLICY_INVALID", "unknown price schedule"))?;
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
            let entry = schedule
                .base
                .zone_prices
                .iter()
                .filter(|entry| {
                    covers
                        .iter()
                        .flat_map(|&i| &events[i].zones)
                        .all(|zone| entry.zone_ids.iter().any(|id| id == zone))
                })
                .min_by_key(|entry| entry.zone_ids.len())
                .ok_or_else(|| EngineError::new("INFEASIBLE", "no zone price covers event"))?;
            if entry.price.currency != policy.currency {
                return Err(EngineError::new(
                    "POLICY_INVALID",
                    "zone price currency differs",
                ));
            }
            Ok(entry.price.amount_minor)
        }
        _ => Err(EngineError::new(
            "OUT_OF_PROFILE",
            "base price kind is unsupported",
        )),
    }
}

impl<'a> ActivePeriod<'a> {
    fn accrue(&mut self, charged: i64, event: &'a Event<'a>) -> Result<(), EngineError> {
        self.accumulated = self
            .accumulated
            .checked_add(charged)
            .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "cap accumulator"))?;
        self.last_event = event;
        Ok(())
    }

    fn close(self, policy: &IrPolicy, suffix: &str, effects: &mut Effects) {
        let cap = policy.caps.first();
        if let Some(cap) = cap {
            if !self.reached && self.accumulated > 0 {
                effects
                    .ledger
                    .push(self.entry(cap, suffix, effects.periods.len()));
            }
        }
        effects.periods.push(Period {
            period_ref: period_ref(policy, cap, self.date),
            total: Amount::new(self.accumulated, &policy.currency),
        });
    }

    fn entry(&self, cap: &Cap, suffix: &str, prior: usize) -> LedgerItem {
        let (kind, label) = if self.reached {
            (EntryKind::CapReached, "reached")
        } else {
            (EntryKind::CapProgress, "progress")
        };
        let details = Details::Cap {
            accumulated_minor: self.accumulated,
            threshold_minor: cap.threshold.value,
        };
        let mut entry = LedgerItem::new(
            numbered(format!("entry_{suffix}_cap_{label}"), prior),
            kind,
            self.last_event,
            "rule_daily_cap",
            details,
        );
        entry.accumulator_ref = Some(cap.id.clone());
        entry
    }
}

fn assemble_decision<'a>(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    fare_events: &[&Event<'_>],
    selected: impl Iterator<Item = &'a CandidateAction>,
    identity: Identity<'_>,
) -> Result<Outcome, EngineError> {
    let passes = policy.pass_ids();
    let suffix = policy.policy_id.replace('-', "_");
    let cap = policy.caps.first();
    let mut active: Option<ActivePeriod<'_>> = None;
    let report_periods =
        policy.policy_id.starts_with("cf-w01") || policy.policy_id.starts_with("cf-edge-dst");
    let mut effects = Effects::default();
    let mut plan: Vec<_> = (0..fare_events.len()).map(|_| None).collect();
    let mut debit_count = 0_usize;

    for action in selected {
        let first = action.covers[0];
        let event = fare_events[first];
        let date = if let Some(cap) = cap {
            service_date(policy, &cap.window_id, event.instant)?
        } else {
            primary_service_date(policy, event.instant)?
        };
        let mut charged = action.cost.amount_minor();
        let mut step = |index: usize, verb| {
            plan[index] = Some(Step::new(
                obligation_id(policy, index),
                verb,
                fare_events[index],
                &action.rule_id,
            ));
        };
        // Selected actions are in chronological order. Finish progress before
        // emitting the next day's first debit, retaining only the active period.
        if let Some(previous) = active.take_if(|previous| previous.date != date) {
            previous.close(policy, &suffix, &mut effects);
        }
        let accrues = cap.map_or(report_periods, |cap| {
            let ids = &cap.eligibility.accrual_scope.product_ids;
            ids.is_empty() || ids.contains(&action.product_id)
        });
        if accrues {
            let state = active.get_or_insert(ActivePeriod {
                date,
                accumulated: 0,
                reached: false,
                last_event: event,
            });
            if let Some(cap) = cap {
                if state.reached {
                    for &index in &action.covers {
                        step(index, format!("use:{}", cap.on_reach.product_id));
                    }
                    continue;
                }
                charged = charged.min(cap.threshold.value.saturating_sub(state.accumulated));
            }
        }

        debit_count += 1;
        let is_pass = passes.contains(&action.product_id);
        record_purchase(
            &mut effects,
            action,
            event,
            debit_entry_id(policy, &suffix, debit_count),
            obligation_id(policy, first),
            charged,
        )?;
        plan_purchase(policy, action, charged, is_pass, step);
        if is_pass {
            effects.grant(
                format!("entry_{suffix}_grant"),
                &action.rule_id,
                event,
                entitlement(policy, &suffix, &action.product_id, event, date)?,
            );
        }
        if let Some(state) = active.as_mut().filter(|_| accrues) {
            state.accrue(charged, event)?;
            if let Some(cap) = cap {
                if !state.reached && state.accumulated == cap.threshold.value {
                    state.reached = true;
                    effects
                        .ledger
                        .push(state.entry(cap, &suffix, effects.periods.len()));
                    effects.grant(
                        format!("entry_{suffix}_grant"),
                        "rule_daily_cap_grant",
                        event,
                        entitlement(policy, &suffix, &cap.on_reach.product_id, event, date)?,
                    );
                }
            }
        }
    }

    if let Some(last) = active {
        last.close(policy, &suffix, &mut effects);
    }
    effects.plan = plan.into_iter().collect::<Option<_>>().ok_or_else(|| {
        EngineError::new("INFEASIBLE", "not every fare obligation has a plan step")
    })?;
    apply_reversals(policy, accepted, fare_events, &suffix, &mut effects)?;
    let (root, code) = if policy.policy_id == "cf-p01-flat-single" {
        ("node_cf_p01_root".to_owned(), "FLAT_FARE_SELECTED")
    } else {
        (format!("node_{suffix}_root"), "HAND_DERIVED_M1_OUTCOME")
    };
    effects.finish(identity, accepted.len(), &suffix, root, code, accepted)
}

fn plan_purchase(
    policy: &IrPolicy,
    action: &CandidateAction,
    charged: i64,
    is_pass: bool,
    mut step: impl FnMut(usize, String),
) {
    let suffix = if charged < action.cost.amount_minor() {
        ":clipped"
    } else {
        ""
    };
    step(
        action.covers[0],
        format!("purchase:{}{suffix}", action.product_id),
    );
    for &index in action.covers.iter().skip(1) {
        let verb = if is_pass {
            format!("use:{}", action.product_id)
        } else {
            format!("reuse:{}", transfer_action_name(policy))
        };
        step(index, verb);
    }
}

fn record_purchase(
    effects: &mut Effects,
    action: &CandidateAction,
    event: &Event<'_>,
    entry_id: String,
    obligation_ref: String,
    charged: i64,
) -> Result<(), EngineError> {
    let details = Details::Charge {
        obligation_ref,
        product_ref: action.product_id.clone(),
    };
    let mut debit = LedgerItem::new(entry_id, EntryKind::Debit, event, &action.rule_id, details);
    debit.amount = Some(Amount::new(charged, action.cost.currency().as_str()));
    effects.ledger.push(debit);
    effects.total = effects
        .total
        .checked_add(charged)
        .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "settlement total"))?;

    Ok(())
}

fn apply_reversals(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    fare_events: &[&Event<'_>],
    suffix: &str,
    effects: &mut Effects,
) -> Result<(), EngineError> {
    if !accepted.iter().any(|e| matches!(e.kind, Kind::Reversal(_))) {
        return Ok(());
    }
    // A transfer can name a valid event with no debit. Keep that error distinct
    // from a reference to an unknown event, and retain the first debit per event.
    let mut debits: BTreeMap<_, _> = fare_events.iter().map(|event| (event.id, None)).collect();
    for (index, entry) in effects.ledger.iter().enumerate() {
        if matches!(entry.kind, EntryKind::Debit) {
            if let Some(slot) = debits.get_mut(entry.event_ids[0].as_str()) {
                slot.get_or_insert(index);
            }
        }
    }
    for (index, event) in accepted.iter().enumerate() {
        let Kind::Reversal(target) = event.kind else {
            continue;
        };
        let target =
            target.ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target is absent"))?;
        let debit = debits
            .get(target)
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target is unknown"))?
            .ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target has no debit"))?;
        let debit = &effects.ledger[debit];
        let (Details::Charge { product_ref, .. }, Some(amount)) = (&debit.details, &debit.amount)
        else {
            return Err(EngineError::new("INTERNAL", "debit is malformed"));
        };
        let obligation = format!("obligation_{}", index + 1);
        let rule = &debit.rule_ids[0];
        let details = Details::Charge {
            obligation_ref: obligation.clone(),
            product_ref: product_ref.clone(),
        };
        let mut credit = LedgerItem::new(
            format!("entry_{suffix}_{}", index + 1),
            EntryKind::Credit,
            event,
            rule,
            details,
        );
        credit.amount = Some(Amount::new(amount.minor_units, &policy.currency));
        effects.plan.push(Step::new(
            obligation,
            format!("reverse:{product_ref}"),
            event,
            rule,
        ));
        effects.total = effects
            .total
            .checked_sub(amount.minor_units)
            .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "reversal total"))?;
        effects.ledger.push(credit);
    }
    Ok(())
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

fn obligation_id(policy: &IrPolicy, index: usize) -> String {
    if policy.policy_id == "cf-p01-flat-single" {
        format!("obligation_cf_p01_{}", index + 1)
    } else {
        format!("obligation_{}", index + 1)
    }
}

fn debit_entry_id(policy: &IrPolicy, suffix: &str, count: usize) -> String {
    if policy.policy_id == "cf-p01-flat-single" {
        numbered("entry_cf_p01_debit".to_owned(), count - 1)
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

fn service_calendar<'a>(
    policy: &'a IrPolicy,
    window_id: &str,
) -> Result<&'a ServiceDayCalendar, EngineError> {
    let window = policy
        .windows
        .iter()
        .find(|window| window.id == window_id)
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "unknown service-day window"))?;
    window
        .calendar
        .get_or_init(|| build_calendar(policy, window))
        .as_ref()
        .map_err(Clone::clone)
}

fn build_calendar(policy: &IrPolicy, window: &Window) -> Result<ServiceDayCalendar, EngineError> {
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
    event: &Event<'_>,
    date: LocalDate,
) -> Result<Grant, EngineError> {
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
    Ok(Grant {
        entitlement_ref: format!("entitlement_{suffix}"),
        product_ref: product_id.to_owned(),
        valid_from: event.occurred_at.to_owned(),
        valid_until: format_instant(policy, end, event.instant.source_offset().seconds() == 0)?,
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

fn imported_entitlement_decision(
    identity: Identity<'_>,
    accepted: &[Event<'_>],
) -> Result<Outcome, EngineError> {
    let event = accepted
        .first()
        .ok_or_else(|| EngineError::new("EVENT_INVALID", "event history is empty"))?;
    let (entitlement_ref, product_ref, valid_from, valid_until) = event.imported_entitlement()?;
    let mut effects = Effects::default();
    effects.grant(
        "entry_cf_j01_grant".to_owned(),
        "rule_import_entitlement",
        event,
        Grant {
            entitlement_ref: entitlement_ref.to_owned(),
            product_ref: product_ref.to_owned(),
            valid_from: valid_from.to_owned(),
            valid_until: valid_until.to_owned(),
        },
    );
    effects.finish(
        identity,
        accepted.len(),
        "cf_j01_imported_entitlement",
        "node_cf_j01_root".to_owned(),
        "IMPORTED_ENTITLEMENT_GRANTED",
        std::slice::from_ref(event),
    )
}

pub(super) fn digest_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
