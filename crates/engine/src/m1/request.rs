//! Strict, bounded single-tap requests shared by online workers and offline replay.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::Value;

use super::{
    canonical_events, evaluate, validate_time, EngineError, Input, IrPolicy, Matcher,
    PreparedPolicy,
};

const MAX_REQUEST: usize = 128 * 1024;
const MAX_EVENTS: usize = 128;

fn invalid(message: &str) -> EngineError {
    EngineError::new("EVENT_INVALID", message)
}

static EVENT_SCHEMA: LazyLock<Result<jsonschema::Validator, EngineError>> = LazyLock::new(|| {
    let schema = serde_json::from_str(include_str!("../../../../spec/fare-event.schema.json"))
        .map_err(|_| EngineError::new("INTERNAL", "invalid embedded event schema"))?;
    jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|_| EngineError::new("INTERNAL", "cannot compile embedded event schema"))
});

fn unsupported(message: &str) -> EngineError {
    EngineError::new("OUT_OF_PROFILE", message)
}

// Resolve policy restrictions once, including for direct users who skip warmup.
#[derive(Clone, Debug)]
pub(super) struct Profile {
    zones: bool,
    modes: bool,
}

// A purchase priced once for the entire period must not hide a cheaper
// zone choice. Broader rows cannot set the price of an eligible subset.
fn one_price(policy: &IrPolicy, product: &super::Product) -> bool {
    let Some(schedule) = policy
        .price_schedules
        .iter()
        .find(|p| p.id == product.price_schedule_id)
    else {
        return false;
    };
    if schedule.base.kind == "flat" {
        return true;
    }
    let allowed = &product.eligibility.zone_ids;
    let rows = &schedule.base.zone_prices;
    let Some(full) = rows
        .iter()
        .filter(|row| allowed.iter().all(|id| row.zone_ids.contains(id)))
        .min_by_key(|row| row.zone_ids.len())
    else {
        return false;
    };
    rows.iter().all(|row| {
        row.price.amount_minor == full.price.amount_minor
            || (!allowed.is_empty()
                && (row.zone_ids.len() > full.zone_ids.len()
                    || row.zone_ids.iter().all(|id| !allowed.contains(id))))
    })
}

impl Profile {
    fn new(policy: &IrPolicy) -> Result<Self, EngineError> {
        EVENT_SCHEMA.as_ref().map_err(Clone::clone)?;
        if policy.windows.len() > 1
            || policy
                .windows
                .iter()
                .any(|w| w.straddle_rule != "obligation_start" || w.grace_seconds != 0)
        {
            return Err(unsupported("expected at most one unextended service day"));
        }
        for window in &policy.windows {
            super::service_calendar(policy, &window.id)?;
        }
        if policy.transfers.len() > 1
            || policy.transfers.iter().any(|t| {
                t.anchor != "first_validation"
                    || t.discount.kind != "set_price"
                    || t.discount.price.amount_minor != 0
                    || !t.allow_return_trip
                    || t.route_change_required
            })
        {
            return Err(unsupported("expected one unrestricted free transfer rule"));
        }
        if policy.products.iter().any(|product| {
            !matches!(
                (product.kind.as_str(), product.charging_basis.as_str()),
                ("single", "boarding") | ("pass", "journey")
            ) || !product.eligibility.product_ids.is_empty()
        }) {
            return Err(unsupported("unsupported boarding product"));
        }
        if let Some(cap) = policy.caps.first() {
            // M1 accrues paid singles, then clips and grants coverage. Competing
            // purchases or narrower benefit scopes require a different optimization.
            let product = |id: &str| policy.products.iter().find(|p| p.id == id);
            let grant =
                product(&cap.on_reach.product_id).ok_or_else(|| unsupported("missing grant"))?;
            let mut paid = policy.products.iter().filter(|p| p.id != grant.id);
            let single = paid
                .next()
                .ok_or_else(|| unsupported("missing paid product"))?;
            let covers = |scope: &Matcher| {
                let includes = |allowed: &[String], required: &[String]| {
                    allowed.is_empty()
                        || (!required.is_empty() && required.iter().all(|id| allowed.contains(id)))
                };
                (scope.product_ids.is_empty() || scope.product_ids.contains(&single.id))
                    && includes(&scope.mode_ids, &single.eligibility.mode_ids)
                    && includes(&scope.zone_ids, &single.eligibility.zone_ids)
            };
            if policy.caps.len() != 1
                || paid.next().is_some()
                || single.kind != "single"
                || grant.kind != "pass"
                || grant.validity_window_id.as_ref() != Some(&cap.window_id)
                || (!policy.transfers.is_empty() && !one_price(policy, single))
                || !covers(&cap.eligibility.accrual_scope)
                || !covers(&cap.eligibility.benefit_scope)
                || !covers(&grant.eligibility)
            {
                return Err(unsupported(
                    "expected a single spend cap with full day coverage",
                ));
            }
        } else if policy
            .products
            .iter()
            .any(|product| product.kind == "pass" && !one_price(policy, product))
        {
            return Err(unsupported("expected a fixed price per purchasable pass"));
        }
        Ok(Self {
            zones: policy.price_schedules.iter().any(|p| p.base.kind == "zone")
                || policy
                    .products
                    .iter()
                    .any(|p| !p.eligibility.zone_ids.is_empty()),
            modes: policy
                .products
                .iter()
                .any(|p| !p.eligibility.mode_ids.is_empty()),
        })
    }
}

impl PreparedPolicy {
    fn boarding_profile(&self) -> Result<&Profile, EngineError> {
        self.boarding
            .get_or_init(|| Profile::new(&self.policy))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Initialize immutable edge resources before a worker reports readiness.
    ///
    /// # Errors
    ///
    /// Returns a typed failure if any rule, calendar or schema cannot serve boarding quotes.
    pub fn prepare_requests(&self) -> Result<(), EngineError> {
        self.boarding_profile().map(|_| ())
    }

    /// Validate and evaluate a complete stateless boarding request (see `spec/edge.md`).
    ///
    /// # Errors
    ///
    /// Rejects ambiguous or incomplete inputs, mismatched policies, unsupported profiles
    /// and exact-solver failures without returning any partial decision.
    pub fn solve_request(&self, bytes: &[u8]) -> Result<Vec<u8>, EngineError> {
        if bytes.len() > MAX_REQUEST {
            return Err(EngineError::new(
                "OUT_OF_PROFILE",
                "request exceeds 128 KiB",
            ));
        }
        let request = policy_core::parse_strict_json(bytes)
            .map_err(|_| invalid("expected strict UTF-8 JSON"))?;
        let valid_id = request["request_id"].as_str().is_some_and(|id| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
        if !valid_id || request.as_object().is_none_or(|map| map.len() != 4) {
            return Err(invalid("invalid request envelope"));
        }
        if request["compiled_ir_digest"] != self.compiled_ir_digest {
            return Err(EngineError::new(
                "POLICY_DIGEST_MISMATCH",
                "worker policy does not match request",
            ));
        }
        let at = request["evaluation_time"]
            .as_str()
            .ok_or_else(|| invalid("missing evaluation time"))?;
        let events = request["events"]
            .as_array()
            .ok_or_else(|| invalid("expected events array"))?;
        self.boarding_profile()?.validate_boardings(events)?;
        let evaluation = validate_time(at)?;
        let accepted = canonical_events(events.iter().map(Input::Json))?;
        if accepted
            .last()
            .is_some_and(|last| last.instant > evaluation)
        {
            return Err(invalid("boarding after evaluation time"));
        }
        match evaluate(&self.policy, &accepted, &self.compiled_ir_digest) {
            Err(error) if error.code() == "INFEASIBLE" => Err(invalid("no eligible fare")),
            result => result?.to_json(),
        }
    }
}

impl Profile {
    fn validate_boardings(&self, events: &[Value]) -> Result<(), EngineError> {
        if !(1..=MAX_EVENTS).contains(&events.len()) {
            return Err(EngineError::new(
                "OUT_OF_PROFILE",
                "expected 1 to 128 events",
            ));
        }
        let schema = EVENT_SCHEMA.as_ref().map_err(Clone::clone)?;
        let mut sources = BTreeMap::new();
        for event in events {
            if !schema.is_valid(event) {
                return Err(invalid("invalid FareEvent"));
            }
            if event["event_type"] != "validate"
                || event.get("quoted_price").is_some()
                || event.get("rider_slot_refs").is_some()
            {
                return Err(EngineError::new(
                    "OUT_OF_PROFILE",
                    "expected an unquoted single-rider validation",
                ));
            }
            let service = &event["service"];
            if (self.zones && !service["zone_refs"].is_array())
                || (self.modes && !service["mode"].is_string())
            {
                return Err(invalid(
                    "missing service attributes required by this policy",
                ));
            }
            if service["zone_refs"].as_array().is_some_and(|ids| {
                !ids.windows(2)
                    .all(|pair| pair[0].as_str() < pair[1].as_str())
            }) {
                return Err(invalid("zone_refs must be sorted and unique"));
            }
            let source = &event["source"];
            let key = (
                source["source_id"].as_str(),
                source["source_sequence"].as_u64(),
            );
            let id = &event["event_id"];
            if sources.insert(key, id).is_some_and(|prior| prior != id) {
                return Err(invalid("source sequence conflict"));
            }
        }
        Ok(())
    }
}
