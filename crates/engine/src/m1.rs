mod capped;
mod components;
mod names;
#[cfg(feature = "compiler")]
mod request;
mod transfers;

use transfers::Transfers;

use std::collections::BTreeMap;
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
use policy_core::{digest_bytes, parse_strict_json, ResourceCertificate, MAX_SAFE_INTEGER};
use serde::Deserialize;
use serde_json::Value;
use solver::{CandidateAction, Obligation};
use timebase::{
    Instant, LocalDate, LocalTime, LocalTimeResolution, ServiceDayCalendar, TimeZoneDatabase,
};

const FUEL: u64 = 1_000_000;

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
    #[serde(rename = "policy_id")]
    names: names::Names,
    authored_policy_digest: String,
    #[serde(deserialize_with = "currency_code")]
    currency: CurrencyCode,
    timezone: String,
    pub(super) tzdb_version: String,
    price_schedules: Vec<PriceSchedule>,
    products: Vec<Product>,
    windows: Vec<Window>,
    caps: Vec<Cap>,
    transfers: Vec<Transfer>,
    resource_certificate: ResourceCertificate,
    #[serde(skip)]
    requires_zones: bool,
    #[serde(skip)]
    requires_mode: bool,
    #[serde(skip)]
    execution: OnceLock<Result<(), EngineError>>,
}

fn currency_code<'de, D: serde::Deserializer<'de>>(source: D) -> Result<CurrencyCode, D::Error> {
    CurrencyCode::new(String::deserialize(source)?).map_err(serde::de::Error::custom)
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
    #[serde(deserialize_with = "identifier_list")]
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
    #[serde(default, deserialize_with = "identifier_list")]
    product_ids: Vec<String>,
    #[serde(default, deserialize_with = "identifier_list")]
    mode_ids: Vec<String>,
    #[serde(default, deserialize_with = "identifier_list")]
    zone_ids: Vec<String>,
}

// Omission means there is no restriction on that dimension. An explicit
// empty list must never widen a product or grant to every boarding.
fn identifier_list<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Vec<String>, D::Error> {
    let ids = Vec::<String>::deserialize(source)?;
    if ids.is_empty() || !ids.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(serde::de::Error::custom("expected a nonempty ordered set"));
    }
    Ok(ids)
}

impl Matcher {
    fn is_empty(&self) -> bool {
        self.product_ids.is_empty() && self.mode_ids.is_empty() && self.zone_ids.is_empty()
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Product {
    id: String,
    kind: String,
    price_schedule_id: String,
    #[serde(skip)]
    schedule: usize,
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
    straddle_rule: String,
    #[allow(dead_code)]
    finalization_lateness_seconds: u64,
    grace_seconds: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cap {
    id: String,
    metric: String,
    window_id: String,
    threshold: Threshold,
    on_reach: OnReach,
    eligibility: CapEligibility,
    #[allow(dead_code)]
    precedence: u32,
    reversal_mode: String,
    accrual_basis: policy_core::AccrualBasis,
    scope: Scope,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    kind: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Threshold {
    kind: String,
    value: i64,
    currency: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OnReach {
    kind: String,
    product_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CapEligibility {
    accrual_scope: Matcher,
    benefit_scope: Matcher,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    #[allow(dead_code)]
    id: String,
    duration_seconds: u64,
    anchor: String,
    maximum_transfers: u32,
    discount: Discount,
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

pub(super) fn validate_time(evaluation_time: &str) -> Result<Instant, EngineError> {
    Instant::parse_rfc3339(evaluation_time)
        .map_err(|error| EngineError::new("INVALID_EVALUATION_TIME", error.to_string()))
}

fn parse_events(bytes: &[u8]) -> Result<Vec<Value>, EngineError> {
    match parse_strict_json(bytes) {
        Ok(Value::Array(events)) => Ok(events),
        Ok(_) => Err(EngineError::new("EVENT_INVALID", "expected events array")),
        Err(error) => Err(EngineError::new("EVENT_INVALID", error.to_string())),
    }
}

pub(super) fn encode_json(value: &impl serde::Serialize) -> Result<Vec<u8>, EngineError> {
    serde_json::to_vec(value).map_err(|error| serialization_error(&error))
}

fn serialization_error(error: &serde_json::Error) -> EngineError {
    EngineError::new("INTERNAL_SERIALIZATION", error.to_string())
}

impl IrPolicy {
    fn check_execution(&self) -> Result<(), EngineError> {
        self.execution
            .get_or_init(|| validate_profile(self))
            .clone()
    }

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
    let value = parse_strict_json(policy_json)
        .map_err(|error| EngineError::new("POLICY_INVALID", error.to_string()))?;
    if compiled_ir.starts_with(policy_core::IR_PREFIX) {
        return solve_ir(
            compiled_ir,
            &policy_core::digest_json(&value).map_err(|error| serialization_error(&error))?,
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
            let value = parse_strict_json(policy_json)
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
            authored: &policy_core::digest_json(value)
                .map_err(|error| serialization_error(&error))?,
            compiled: &digest_bytes(compiled_ir),
        },
        &canonical_events(parse_events(events_json)?.iter().map(Input::Json))?,
    )?)
}

pub(super) fn decode_ir(bytes: &[u8]) -> Result<IrPolicy, EngineError> {
    let mut policy: IrPolicy =
        policy_core::read_ir(bytes).map_err(|error| EngineError::new("POLICY_INVALID", error))?;
    if policy.ir_version != "1" || policy.profile != "real-time-m1" {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "compiled policy is outside the real-time M1 profile",
        ));
    }
    if policy.products.is_empty()
        || !policy.products.windows(2).all(|p| p[0].id < p[1].id)
        || !policy.price_schedules.windows(2).all(|s| s[0].id < s[1].id)
    {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "expected unique, ordered products and price schedules",
        ));
    }
    let derived = ResourceCertificate::derive(
        policy
            .price_schedules
            .iter()
            .map(|s| s.base.zone_prices.len()),
        policy.products.len(),
        policy.windows.len(),
        policy.caps.len(),
        policy
            .transfers
            .iter()
            .map(|t| u64::from(t.maximum_transfers)),
    );
    if derived.as_ref() != Some(&policy.resource_certificate) {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "resource certificate does not match the compiled rules",
        ));
    }
    policy.validate_amounts()?;
    if policy
        .transfers
        .iter()
        .any(|rule| rule.duration_seconds == 0)
    {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "transfer duration must be positive",
        ));
    }
    if policy.caps.iter().any(|cap| {
        cap.metric != "spend"
            || cap.scope.kind != "fare_account"
            || !cap.accrual_basis.is_m1()
            || cap.eligibility.accrual_scope.is_empty()
            || cap.eligibility.benefit_scope.is_empty()
            || cap.threshold.kind != "fixed"
            || cap.on_reach.kind != "grant_product"
            || cap.reversal_mode != "replay_until_finalized"
    }) {
        return Err(EngineError::new(
            "POLICY_INVALID",
            "unsupported compiled cap terms",
        ));
    }
    policy.requires_zones = policy.resource_certificate.zone_price_entry_count() > 0;
    for product in &mut policy.products {
        policy.requires_zones |= !product.eligibility.zone_ids.is_empty();
        policy.requires_mode |= !product.eligibility.mode_ids.is_empty();
        product.schedule = policy
            .price_schedules
            .binary_search_by(|s| s.id.cmp(&product.price_schedule_id))
            .map_err(|_| EngineError::new("POLICY_INVALID", "unknown price schedule"))?;
        if product.eligibility.is_empty() {
            return Err(EngineError::new(
                "POLICY_INVALID",
                "product eligibility is empty",
            ));
        }
    }
    if policy.caps.is_empty()
        && policy
            .products
            .iter()
            .any(|product| product.kind == "pass" && !capped::one_price(&policy, product))
    {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "expected one price covering the entire scope of each purchasable pass",
        ));
    }
    Ok(policy)
}

fn unsupported(message: &str) -> EngineError {
    EngineError::new("OUT_OF_PROFILE", message)
}

// Resolve policy restrictions once, including for direct users who skip warmup.
fn validate_profile(policy: &IrPolicy) -> Result<(), EngineError> {
    if policy.windows.len() > 1
        || policy
            .windows
            .iter()
            .any(|w| w.straddle_rule != "obligation_start" || w.grace_seconds != 0)
    {
        return Err(unsupported("expected at most one unextended service day"));
    }
    for window in &policy.windows {
        service_calendar(policy, &window.id)?;
    }
    if policy.transfers.len() > 1 || policy.transfers.iter().any(|t| !t.unrestricted_free()) {
        return Err(unsupported("expected one unrestricted free transfer rule"));
    }
    for product in &policy.products {
        let supported = match (product.kind.as_str(), product.charging_basis.as_str()) {
            ("single", "boarding") => product.validity_window_id.is_none(),
            ("pass", "journey") => policy
                .windows
                .first()
                .is_some_and(|window| product.validity_window_id.as_ref() == Some(&window.id)),
            _ => false,
        };
        if !supported || !product.eligibility.product_ids.is_empty() {
            return Err(unsupported("unsupported boarding product"));
        }
    }
    Ok(())
}

fn evaluate(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    compiled_ir_digest: &str,
) -> Result<Outcome, EngineError> {
    let identity = Identity {
        currency: policy.currency.as_str(),
        tzdb_version: &policy.tzdb_version,
        authored: &policy.authored_policy_digest,
        compiled: compiled_ir_digest,
    };
    policy.check_execution()?;
    let mut fare_events = Vec::with_capacity(accepted.len());
    for event in accepted {
        match event.kind {
            Kind::Fare => {
                if (policy.requires_zones && event.zones.is_empty())
                    || (policy.requires_mode && event.mode.is_none_or(str::is_empty))
                {
                    return Err(EngineError::new(
                        "EVENT_INVALID",
                        "missing service attributes required by this policy",
                    ));
                }
                fare_events.push(event);
            }
            Kind::Imported => return imported_entitlement_decision(identity, accepted),
            Kind::Reversal(_) => {}
        }
    }
    if !policy.caps.is_empty() {
        let offer = capped::Offer::new(policy)?;
        let choices = offer.choose(policy, &fare_events)?;
        return assemble_decision(
            policy,
            accepted,
            &fare_events,
            offer.rides(&choices),
            identity,
        );
    }
    let transfers = Transfers::new(policy, &fare_events)?;
    let mut candidates = build_actions(policy, &fare_events, &transfers)?;
    // A complete, disjoint cover at a certified width of one has no alternatives.
    // Its only search path costs the root and one node per mandatory purchase.
    if transfers.bound == 1 && (candidates.len() as u64) < FUEL {
        candidates.sort_unstable_by_key(|action| action.covers[0]);
        let covered = candidates
            .iter()
            .flat_map(|action| action.covers.iter().copied());
        if covered.eq(0..fare_events.len()) {
            return assemble_decision(
                policy,
                accepted,
                &fare_events,
                candidates.iter().map(Ride::from),
                identity,
            );
        }
    }
    let mut request = solver::SolveRequest {
        currency: policy.currency.clone(),
        obligations: fare_events
            .iter()
            .enumerate()
            .map(|(index, _)| Obligation {
                id: policy.names.obligation(index),
            })
            .collect(),
        candidates,
        certificate: solver::ResourceCertificate {
            max_candidates_per_obligation: transfers.bound,
        },
        committed_ledger_prefix: Vec::new(),
        fuel: FUEL,
    };
    let mut selected = components::select(&request)
        .map_err(|error| EngineError::new(error.code(), error.to_string()))?;
    assign_boardings(policy, &fare_events, &mut request.candidates, &mut selected)?;
    assemble_decision(
        policy,
        accepted,
        &fare_events,
        selected
            .into_iter()
            .map(|index| Ride::from(&request.candidates[index])),
        identity,
    )
}

// A cover identifies what a ticket can serve. Each boarding in the rider's
// plan needs exactly one owner. See spec/ledger.md for the assignment order.
fn assign_boardings(
    policy: &IrPolicy,
    events: &[&Event<'_>],
    actions: &mut [CandidateAction],
    selected: &mut Vec<usize>,
) -> Result<(), EngineError> {
    // The solver supplies canonical action-ID order, including for tied starts.
    selected.sort_by_key(|&i| actions[i].covers[0]);
    let n = events.len();
    if selected
        .iter()
        .map(|&i| actions[i].covers.len())
        .sum::<usize>()
        == n
    {
        return Ok(());
    }
    let mut assigned = vec![false; n];
    for &i in selected.iter().rev() {
        let action = &mut actions[i];
        let original = action.covers.len();
        action
            .covers
            .retain(|&j| !std::mem::replace(&mut assigned[j], true));
        if !action.covers.is_empty() && action.covers.len() < original {
            let product = policy.product(&action.product_id)?;
            let price = policy
                .base_price(product)
                .price_for(events, &action.covers)?;
            if price != Some(action.cost.amount_minor()) {
                return Err(EngineError::new(
                    "OUT_OF_PROFILE",
                    "overlap changes the assigned fare",
                ));
            }
        }
    }
    // Only zero-cost candidates can lack an exclusive boarding in an optimum.
    selected.retain(|&i| !actions[i].covers.is_empty());
    selected.sort_unstable_by_key(|&i| actions[i].covers[0]);
    Ok(())
}

impl IrPolicy {
    fn product(&self, id: &str) -> Result<&Product, EngineError> {
        self.products
            .binary_search_by(|product| product.id.as_str().cmp(id))
            .map(|index| &self.products[index])
            .map_err(|_| EngineError::new("POLICY_INVALID", "unknown product"))
    }

    fn base_price(&self, product: &Product) -> &BasePrice {
        // decode_ir resolves every schedule index before publishing this immutable policy.
        &self.price_schedules[product.schedule].base
    }

    fn validate_amounts(&self) -> Result<(), EngineError> {
        let valid = |currency: &str, value: i64| {
            currency == self.currency.as_str() && (0..=MAX_SAFE_INTEGER).contains(&value)
        };
        let price = |p: &MoneyWire| valid(&p.currency, p.amount_minor);
        for schedule in &self.price_schedules {
            let base = &schedule.base;
            let rows = &base.zone_prices;
            let supported = match (
                base.kind.as_str(),
                &base.price,
                base.zone_selection.as_deref(),
            ) {
                ("flat", Some(p), None) => rows.is_empty() && price(p),
                ("zone", None, Some("highest_zone")) => {
                    !rows.is_empty() && rows.iter().all(|row| price(&row.price))
                }
                _ => false,
            };
            if !supported {
                return Err(EngineError::new(
                    "POLICY_INVALID",
                    "invalid compiled price schedule",
                ));
            }
        }
        if self.transfers.iter().any(|t| !price(&t.discount.price))
            || self
                .caps
                .iter()
                .any(|c| !valid(&c.threshold.currency, c.threshold.value))
        {
            return Err(EngineError::new(
                "POLICY_INVALID",
                "invalid compiled currency or minor units",
            ));
        }
        Ok(())
    }
}

fn build_actions(
    policy: &IrPolicy,
    events: &[&Event<'_>],
    transfers: &Transfers<'_>,
) -> Result<Vec<CandidateAction>, EngineError> {
    let mut actions = Vec::new();
    for product in &policy.products {
        let eligible = events
            .iter()
            .enumerate()
            .filter(|(_, event)| matches_event(&product.eligibility, event))
            .map(|(index, _)| index);
        let base = policy.base_price(product);
        let mut add = |covers: Vec<usize>| {
            let Some(cost) = base.price_for(events, &covers)? else {
                return Ok(());
            };
            actions.push(CandidateAction {
                action_id: format!(
                    "action:{}:{:08}:{:08}",
                    product.id,
                    covers[0],
                    actions.len()
                ),
                product_id: product.id.clone(),
                product_priority: product.priority,
                rule_id: policy.names.rule(&product.id).to_owned(),
                cost: Money::new(cost, policy.currency.clone()),
                covers,
            });
            Ok(())
        };
        match product.kind.as_str() {
            "single" => transfers.singles(events, &eligible.collect::<Vec<_>>(), base, add)?,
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

fn contains(ids: &[String], id: &str) -> bool {
    ids.binary_search_by(|key| key.as_str().cmp(id)).is_ok()
}

fn matches_event(matcher: &Matcher, event: &Event<'_>) -> bool {
    (matcher.zone_ids.is_empty() || event.zones.iter().all(|id| contains(&matcher.zone_ids, id)))
        && (matcher.mode_ids.is_empty()
            || event
                .mode
                .is_some_and(|mode| contains(&matcher.mode_ids, mode)))
}

impl ZonePrice {
    fn covers(&self, event: &Event<'_>) -> bool {
        event.zones.iter().all(|id| contains(&self.zone_ids, id))
    }
}

impl BasePrice {
    fn price_for(
        &self,
        events: &[&Event<'_>],
        covers: &[usize],
    ) -> Result<Option<i64>, EngineError> {
        if let Some(price) = &self.price {
            return Ok(Some(price.amount_minor));
        }
        let mut width = usize::MAX;
        let mut price = None;
        for row in &self.zone_prices {
            let n = row.zone_ids.len();
            if n > width || !covers.iter().all(|&i| row.covers(events[i])) {
                continue;
            }
            // A narrower row can still disambiguate a wider pair.
            if n < width {
                width = n;
                price = Some(row.price.amount_minor);
            } else if price != Some(row.price.amount_minor) {
                price = None;
            }
        }
        if width != usize::MAX && price.is_none() {
            return Err(EngineError::new(
                "POLICY_INVALID",
                "conflicting prices for the same zone span",
            ));
        }
        Ok(price)
    }
}

impl<'a> ActivePeriod<'a> {
    fn accrue(
        &mut self,
        charged: i64,
        event: &'a Event<'a>,
        policy: &IrPolicy,
        effects: &mut Effects,
    ) -> Result<(), EngineError> {
        self.accumulated = self
            .accumulated
            .checked_add(charged)
            .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "cap accumulator"))?;
        self.last_event = event;
        if let Some(cap) = policy
            .caps
            .first()
            .filter(|cap| self.accumulated == cap.threshold.value)
        {
            self.reached = true;
            effects
                .ledger
                .push(self.entry(cap, &policy.names.suffix, effects.periods.len()));
            effects.grant(
                format!("entry_{}_grant", policy.names.suffix),
                "rule_daily_cap_grant",
                event,
                entitlement(
                    policy,
                    policy.product(&cap.on_reach.product_id)?,
                    event,
                    self.date,
                )?,
            );
        }
        Ok(())
    }

    fn close(self, policy: &IrPolicy, effects: &mut Effects) {
        let cap = policy.caps.first();
        if let Some(cap) = cap {
            if !self.reached && self.accumulated > 0 {
                effects
                    .ledger
                    .push(self.entry(cap, &policy.names.suffix, effects.periods.len()));
            }
        }
        effects.periods.push(Period {
            period_ref: period_ref(policy, cap, self.date),
            total: Amount::new(self.accumulated, policy.currency.as_str()),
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

// Earlier purchase indices break ties between otherwise equivalent capped plans.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Choice {
    Buy { amount: i64, clipped: bool },
    Transfer,
    Grant,
}

struct Ride<'a> {
    product_id: &'a str,
    rule_id: &'a str,
    covers: &'a [usize],
    choice: Choice,
}

impl<'a> From<&'a CandidateAction> for Ride<'a> {
    fn from(action: &'a CandidateAction) -> Self {
        Self {
            product_id: &action.product_id,
            rule_id: &action.rule_id,
            covers: &action.covers,
            choice: Choice::Buy {
                amount: action.cost.amount_minor(),
                clipped: false,
            },
        }
    }
}

fn assemble_decision<'a>(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    fare_events: &[&Event<'_>],
    selected: impl Iterator<Item = Ride<'a>>,
    identity: Identity<'_>,
) -> Result<Outcome, EngineError> {
    let cap = policy.caps.first();
    let mut active: Option<ActivePeriod<'_>> = None;

    let mut effects = Effects::default();
    let mut plan: Vec<_> = (0..fare_events.len()).map(|_| None).collect();
    let mut debit_count = 0_usize;

    for action in selected {
        let first = action.covers[0];
        let event = fare_events[first];
        let mut step = |index: usize, verb| {
            plan[index] = Some(Step::new(
                policy.names.obligation(index),
                verb,
                fare_events[index],
                action.rule_id,
            ));
        };
        let (charged, clipped) = match action.choice {
            Choice::Transfer => {
                step(first, format!("reuse:{}", policy.names.transfer()));
                continue;
            }
            Choice::Grant => {
                step(first, format!("use:{}", action.product_id));
                continue;
            }
            Choice::Buy { amount, clipped } => (amount, clipped),
        };
        let product = policy.product(action.product_id)?;
        let date = if let Some(cap) = cap {
            service_date(policy, &cap.window_id, event.instant)?
        } else {
            primary_service_date(policy, event.instant)?
        };
        // Selected actions are in chronological order. Finish progress before
        // emitting the next day's first debit, retaining only the active period.
        if let Some(previous) = active.take_if(|previous| previous.date != date) {
            previous.close(policy, &mut effects);
        }
        if cap.is_some() || policy.names.reports_periods() {
            active.get_or_insert(ActivePeriod {
                date,
                accumulated: 0,
                reached: false,
                last_event: event,
            });
        }
        debit_count += 1;
        let is_pass = product.kind == "pass";
        record_purchase(
            &mut effects,
            &action,
            event,
            policy.names.debit(debit_count),
            policy.names.obligation(first),
            Amount::new(charged, policy.currency.as_str()),
        )?;
        plan_purchase(policy, &action, clipped, is_pass, step);
        if is_pass {
            effects.grant(
                format!("entry_{}_grant", policy.names.suffix),
                action.rule_id,
                event,
                entitlement(policy, product, event, date)?,
            );
        }
        if let Some(state) = active.as_mut() {
            state.accrue(charged, event, policy, &mut effects)?;
        }
    }

    if let Some(last) = active {
        last.close(policy, &mut effects);
    }
    effects.plan = plan.into_iter().collect::<Option<_>>().ok_or_else(|| {
        EngineError::new("INFEASIBLE", "not every fare obligation has a plan step")
    })?;
    apply_reversals(policy, accepted, fare_events, &mut effects)?;
    let (root, code) = policy.names.root();
    effects.finish(
        identity,
        accepted.len(),
        &policy.names.suffix,
        root,
        code,
        accepted,
    )
}

fn plan_purchase(
    policy: &IrPolicy,
    action: &Ride<'_>,
    clipped: bool,
    is_pass: bool,
    mut step: impl FnMut(usize, String),
) {
    let suffix = if clipped { ":clipped" } else { "" };
    step(
        action.covers[0],
        format!("purchase:{}{suffix}", action.product_id),
    );
    for &index in action.covers.iter().skip(1) {
        let verb = if is_pass {
            format!("use:{}", action.product_id)
        } else {
            format!("reuse:{}", policy.names.transfer())
        };
        step(index, verb);
    }
}

fn record_purchase(
    effects: &mut Effects,
    action: &Ride<'_>,
    event: &Event<'_>,
    entry_id: String,
    obligation_ref: String,
    amount: Amount,
) -> Result<(), EngineError> {
    let details = Details::Charge {
        obligation_ref,
        product_ref: action.product_id.to_owned(),
    };
    let mut debit = LedgerItem::new(entry_id, EntryKind::Debit, event, action.rule_id, details);
    let charged = amount.minor_units;
    debit.amount = Some(amount);
    effects.ledger.push(debit);
    effects.total = effects
        .total
        .checked_add(charged)
        .filter(|&total| total <= MAX_SAFE_INTEGER)
        .ok_or_else(|| EngineError::new("ARITHMETIC_OVERFLOW", "settlement total"))?;

    Ok(())
}

fn apply_reversals(
    policy: &IrPolicy,
    accepted: &[Event<'_>],
    fare_events: &[&Event<'_>],
    effects: &mut Effects,
) -> Result<(), EngineError> {
    if accepted.len() == fare_events.len() {
        return Ok(());
    }
    if !effects.entitlements.is_empty()
        || !effects.periods.is_empty()
        || effects.ledger.len() != fare_events.len()
    {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "reversals require independent single-ticket debits",
        ));
    }
    // Merge the priced boardings and credits once in canonical order. An
    // outstanding debit can be consumed only after it has appeared, and only once.
    let mut purchases = std::mem::take(&mut effects.ledger)
        .into_iter()
        .zip(std::mem::take(&mut effects.plan));
    let mut outstanding = BTreeMap::new();
    for (index, event) in accepted.iter().enumerate() {
        let obligation = policy.names.obligation(index);
        let Kind::Reversal(target) = event.kind else {
            let (mut debit, mut step) = purchases
                .next()
                .ok_or_else(|| EngineError::new("INTERNAL", "missing independent purchase"))?;
            let Details::Charge { obligation_ref, .. } = &mut debit.details else {
                return Err(EngineError::new(
                    "INTERNAL",
                    "expected an independent debit",
                ));
            };
            debit.entry_id = policy.names.debit(index + 1);
            obligation_ref.clone_from(&obligation);
            step.obligation_ref = obligation;
            outstanding.insert(event.id, index);
            effects.ledger.push(debit);
            effects.plan.push(step);
            continue;
        };
        let target =
            target.ok_or_else(|| EngineError::new("EVENT_INVALID", "reversal target is absent"))?;
        let debit = outstanding.remove(target).ok_or_else(|| {
            EngineError::new("EVENT_INVALID", "reversal target has no outstanding debit")
        })?;
        let debit = &effects.ledger[debit];
        let (Details::Charge { product_ref, .. }, Some(amount)) = (&debit.details, &debit.amount)
        else {
            return Err(EngineError::new("INTERNAL", "debit is malformed"));
        };
        let rule = &debit.rule_ids[0];
        let details = Details::Charge {
            obligation_ref: obligation.clone(),
            product_ref: product_ref.clone(),
        };
        let mut credit = LedgerItem::new(
            format!("entry_{}_{}", policy.names.suffix, index + 1),
            EntryKind::Credit,
            event,
            rule,
            details,
        );
        credit.amount = Some(Amount::new(amount.minor_units, policy.currency.as_str()));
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
    let base = if policy.names.helsinki() {
        "hsl-day"
    } else if let Some(cap) = cap {
        &cap.id
    } else {
        policy
            .windows
            .first()
            .map_or("service-day", |window| &window.id)
    };
    format!("{base}:{}{}", format_date(date), policy.names.period_suffix)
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
    product: &Product,
    event: &Event<'_>,
    date: LocalDate,
) -> Result<Grant, EngineError> {
    let window_id = product
        .validity_window_id
        .as_deref()
        .ok_or_else(|| EngineError::new("POLICY_INVALID", "entitlement window is absent"))?;
    let end = service_calendar(policy, window_id)?
        .bounds(date)
        .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?
        .end;
    Ok(Grant {
        entitlement_ref: format!("entitlement_{}", policy.names.suffix),
        product_ref: product.id.clone(),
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
    let [event @ Event {
        kind: Kind::Imported,
        ..
    }] = accepted
    else {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "expected one standalone entitlement import",
        ));
    };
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
