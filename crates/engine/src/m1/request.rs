//! Strict, bounded single-tap requests shared by online workers and offline replay.

use std::sync::LazyLock;

use serde_json::Value;

use super::{
    canonical_events, capped, evaluate, unsupported, validate_time, EngineError, Input,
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

impl PreparedPolicy {
    /// Initialize immutable edge resources before a worker reports readiness.
    ///
    /// # Errors
    ///
    /// Returns a typed failure if any rule, calendar or schema cannot serve boarding quotes.
    pub fn prepare_requests(&self) -> Result<(), EngineError> {
        EVENT_SCHEMA.as_ref().map_err(Clone::clone)?;
        self.policy.check_execution()?;
        if !self.policy.caps.is_empty() {
            capped::Offer::new(&self.policy)?;
        }
        Ok(())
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
        validate_boardings(events)?;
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

fn validate_boardings(events: &[Value]) -> Result<(), EngineError> {
    if !(1..=MAX_EVENTS).contains(&events.len()) {
        return Err(EngineError::new(
            "OUT_OF_PROFILE",
            "expected 1 to 128 events",
        ));
    }
    let schema = EVENT_SCHEMA.as_ref().map_err(Clone::clone)?;
    for event in events {
        if !schema.is_valid(event) {
            return Err(invalid("invalid FareEvent"));
        }
        if event["event_type"] != "validate" {
            return Err(unsupported("expected a single-tap validation"));
        }
    }
    Ok(())
}
