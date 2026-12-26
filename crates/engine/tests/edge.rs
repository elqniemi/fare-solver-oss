//! Boarding quotes must agree with the hand-derived decisions, online and offline.
#![cfg(feature = "compiler")]

use std::error::Error;
use std::fs;
use std::path::Path;

use fare_solver_engine::PreparedPolicy;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn fixture(case: &str) -> Result<(PreparedPolicy, Value, Vec<u8>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance")
        .join(case);
    let read = |file: &str| fs::read(path.join(file));
    let policy = policy_core::compile_json(&read("policy.json")?)?;
    let manifest: Value = serde_json::from_slice(&read("case.json")?)?;
    let events: Value = serde_json::from_slice(&read("events.json")?)?;
    let expected: Value = serde_json::from_slice(&read("expected-decision.json")?)?;
    let request = json!({
        "request_id": "test-trip_1", "compiled_ir_digest": policy.compiled_ir_digest(),
        "evaluation_time": manifest["evaluation_at"], "events": events,
    });
    Ok((
        PreparedPolicy::new(&policy)?,
        request,
        serde_json::to_vec(&expected)?,
    ))
}

#[test]
fn shared_policy_replays_independent_boardings() -> Result<()> {
    for case in [
        "CF-P01/flat-single",
        "CF-SYS-HSL/ab-day-with-abc-single",
        "CF-SYS-HSL/ab-transfer",
    ] {
        let (policy, mut request, expected) = fixture(case)?;
        assert_eq!(
            policy.solve_request(&serde_json::to_vec(&request)?)?,
            expected
        );
        let events = request["events"].as_array_mut().ok_or("missing events")?;
        events.push(events[0].clone());
        events.reverse();
        assert_eq!(
            policy.solve_request(&serde_json::to_vec(&request)?)?,
            expected
        );
    }
    Ok(())
}

#[test]
fn boarding_requests_fail_closed() -> Result<()> {
    let (policy, request, _) = fixture("CF-SYS-HSL/ab-day-with-abc-single")?;
    let rejected = |data: &[u8]| {
        policy
            .solve_request(data)
            .err()
            .ok_or("accepted invalid request")
    };
    for (pointer, value, code) in [
        ("/request_id", json!(""), "EVENT_INVALID"),
        ("/request_id", json!("bad id"), "EVENT_INVALID"),
        (
            "/evaluation_time",
            json!("2026-03-10T10:00:00"),
            "INVALID_EVALUATION_TIME",
        ),
        (
            "/compiled_ir_digest",
            json!("unknown"),
            "POLICY_DIGEST_MISMATCH",
        ),
        ("/events", json!([]), "OUT_OF_PROFILE"),
        (
            "/events",
            json!(vec![&request["events"][0]; 129]),
            "OUT_OF_PROFILE",
        ),
        ("/events/0/service", json!({"mode":"bus"}), "EVENT_INVALID"),
        (
            "/events/0/service/zone_refs",
            json!(["B", "A"]),
            "EVENT_INVALID",
        ),
        (
            "/events/0/account_ref",
            json!("acct_test_wrong"),
            "EVENT_INVALID",
        ),
        (
            "/events/1/source/source_sequence",
            json!(1),
            "EVENT_INVALID",
        ),
        (
            "/events/0/event_data/kind",
            json!("tap_out"),
            "EVENT_INVALID",
        ),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(pointer).ok_or("unknown pointer")? = value;
        assert_eq!(
            rejected(&serde_json::to_vec(&bad)?)?.code(),
            code,
            "{pointer}"
        );
    }
    let bytes = request.to_string();
    for field in [r#""request_id":"other""#, r#""unexpected":false"#] {
        assert_eq!(
            rejected(format!("{{{field},{}", &bytes[1..]).as_bytes())?.code(),
            "EVENT_INVALID"
        );
    }
    assert_eq!(rejected(&vec![0; 128 * 1024 + 1])?.code(), "OUT_OF_PROFILE");
    Ok(())
}
