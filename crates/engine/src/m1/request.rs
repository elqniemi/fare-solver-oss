//! Strict, bounded single-tap requests shared by online workers and offline replay.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::Value;

use super::{
    canonical_events, capped, evaluate, validate_time, EngineError, Input, IrPolicy, PreparedPolicy,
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
        if !policy.caps.is_empty() {
            capped::Offer::new(policy)?;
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
            if service.get("distance").is_some() || service.get("stop_sequence").is_some() {
                return Err(unsupported("unsupported distance or stop observation"));
            }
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
