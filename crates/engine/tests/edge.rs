//! Boarding quotes must agree with the hand-derived decisions, online and offline.
#![cfg(feature = "compiler")]

use std::error::Error;
use std::fs;
use std::path::Path;

use fare_solver_engine::PreparedPolicy;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DAY: &str = "CF-SYS-HSL/ab-day-with-abc-single";
const CAP: &str = "CF-SYS-HSL/ab-single";

fn read(case: &str, file: &str) -> Result<Value> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance")
        .join(case);
    Ok(serde_json::from_slice(&fs::read(dir.join(file))?)?)
}

fn inputs(case: &str) -> Result<(Value, Value)> {
    let request = json!({
        "request_id": "test-trip_1", "evaluation_time": read(case, "case.json")?["evaluation_at"],
        "events": read(case, "events.json")?,
    });
    Ok((read(case, "policy.json")?, request))
}

fn prepare(policy: &Value, request: &mut Value) -> Result<PreparedPolicy> {
    let compiled = policy_core::compile_json(&serde_json::to_vec(policy)?)?;
    request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
    Ok(PreparedPolicy::new(&compiled)?)
}

fn fixture(case: &str) -> Result<(PreparedPolicy, Value)> {
    let (source, mut request) = inputs(case)?;
    Ok((prepare(&source, &mut request)?, request))
}

fn decision(policy: &PreparedPolicy, request: &Value) -> Result<Value> {
    Ok(serde_json::from_slice(
        &policy.solve_request(&serde_json::to_vec(request)?)?,
    )?)
}

fn total(decision: &Value) -> &Value {
    &decision["settlement_instruction"]["amount"]["minor_units"]
}

#[test]
fn shared_policy_replays_independent_boardings() -> Result<()> {
    for case in [
        "CF-P01/flat-single",
        DAY,
        "CF-SYS-HSL/ab-transfer",
        "CF-SYS-HSL/offline-two-days",
        "CF-SYS-HSL/cap-before-transfer",
        "CF-SYS-HSL/overlapping-zone-transfers",
        "CF-SYS-HSL/overlapping-pass-single",
    ] {
        let (policy, mut request) = fixture(case)?;
        let expected = serde_json::to_vec(&read(case, "expected-decision.json")?)?;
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
    let (policy, request) = fixture(DAY)?;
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
        (
            "/evaluation_time",
            json!("2026-06-10T00:00:00Z"),
            "EVENT_INVALID",
        ),
        ("/events/0/service/zone_refs", json!(["Z"]), "EVENT_INVALID"),
        ("/events", json!([]), "OUT_OF_PROFILE"),
        (
            "/events",
            json!(vec![&request["events"][0]; 129]),
            "OUT_OF_PROFILE",
        ),
        ("/events/0/service", json!({"mode":"bus"}), "EVENT_INVALID"),
        (
            "/events/0/service",
            json!({"zone_refs":["A","B"], "distance":{
                "value":1000, "unit":"metre", "source":"network_table"
            }}),
            "OUT_OF_PROFILE",
        ),
        (
            "/events/0/service",
            json!({"zone_refs":["A","B"], "stop_sequence":{
                "origin_sequence":4, "destination_sequence":11, "stops_travelled":7
            }}),
            "OUT_OF_PROFILE",
        ),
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

#[test]
fn raw_solves_require_the_same_fare_evidence_as_boarding_requests() -> Result<()> {
    let (policy, request) = fixture(CAP)?;
    let mut event = request["events"][0].clone();
    let solve =
        |event: &Value| policy.solve_values(std::slice::from_ref(event), "2026-06-11T00:00:00Z");
    solve(&event)?;
    for service in [
        json!({"mode":"bus"}),
        json!({"zone_refs":[]}),
        json!({"zone_refs":["A", 4]}),
        json!({"zone_refs":["A","A"]}),
        json!({"zone_refs":["B","A"]}),
    ] {
        event["service"] = service;
        assert_eq!(
            solve(&event).err().ok_or("missing evidence")?.code(),
            "EVENT_INVALID"
        );
    }
    let (flat, mut request) = fixture("CF-P01/flat-single")?;
    let event = &mut request["events"][0];
    event["service"] = json!({"operator_ref":"test"});
    let error = flat
        .solve_values(std::slice::from_ref(event), "2026-03-10T12:00:00Z")
        .err()
        .ok_or("missing mode")?;
    assert_eq!(error.code(), "EVENT_INVALID");
    Ok(())
}

#[test]
fn repeated_passes_progress_and_flat_debits_keep_causal_ids() -> Result<()> {
    for (case, daily, grants) in [
        ("CF-P01/flat-single", 300, 0),
        (CAP, 320, 0),
        (DAY, 1240, 2),
    ] {
        let (policy, mut request) = fixture(case)?;
        let tomorrow = |at: &Value| -> Result<Value> {
            Ok(json!(at
                .as_str()
                .ok_or("missing timestamp")?
                .replace("-10T", "-11T")))
        };
        request["evaluation_time"] = tomorrow(&request["evaluation_time"])?;
        let events = request["events"].as_array_mut().ok_or("missing events")?;
        for (index, mut event) in events.clone().into_iter().enumerate() {
            event["event_id"] = json!(format!("evt_again_{index}"));
            event["source"]["source_sequence"] = json!(index + 100);
            event["occurred_at"] = tomorrow(&event["occurred_at"])?;
            events.push(event);
        }
        let bytes = policy.solve_request(&serde_json::to_vec(&request)?)?;
        let decision: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(total(&decision), 2 * daily);
        let ledger = decision["ledger_delta"]
            .as_array()
            .ok_or("missing ledger")?;
        assert!(ledger
            .windows(2)
            .all(|pair| pair[0]["effective_at"].as_str() <= pair[1]["effective_at"].as_str()));
        let pass = decision["entitlements"]
            .as_array()
            .ok_or("missing grants")?;
        assert_eq!(pass.len(), grants);
        if grants == 2 {
            assert_ne!(pass[0]["entitlement_ref"], pass[1]["entitlement_ref"]);
        }
        request["events"]
            .as_array_mut()
            .ok_or("missing events")?
            .reverse();
        assert_eq!(bytes, policy.solve_request(&serde_json::to_vec(&request)?)?);
    }
    Ok(())
}

#[test]
fn direct_solves_never_replace_a_paid_transfer_with_a_second_full_fare() -> Result<()> {
    let (mut source, request) = inputs("CF-J03/free-transfer-within-window")?;
    source["journey_rules"]["transfers"][0]["discount"]["price"]["amount_minor"] = json!(100);
    let policy = policy_core::compile_json(&serde_json::to_vec(&source)?)?;
    let events = serde_json::to_vec(&request["events"])?;
    let at = request["evaluation_time"].as_str().ok_or("time")?;
    let error = fare_solver_engine::solve_json(&policy, &events, at)
        .err()
        .ok_or("charged two full fares")?;
    assert_eq!(error.code(), "OUT_OF_PROFILE");
    Ok(())
}

#[test]
fn unsupported_rules_fail_on_activation_and_first_request() -> Result<()> {
    let (source, mut request) = inputs(CAP)?;
    for (pointer, value) in [
        (
            "/journey_rules/transfers/0/discount/price/amount_minor",
            json!(100),
        ),
        ("/journey_rules/transfers/0/allow_return_trip", json!(false)),
        (
            "/journey_rules/transfers/0/route_change_required",
            json!(true),
        ),
        ("/windows/0/grace_seconds", json!(180)),
        ("/products/0/validity_window_id", json!("service-day")),
        ("/products/0/eligibility/zone_ids", json!(["A", "B", "C"])),
        (
            "/caps/0/eligibility/accrual_scope",
            json!({"mode_ids":["tram"]}),
        ),
        (
            "/caps/0/eligibility/benefit_scope",
            json!({"zone_ids":["B"]}),
        ),
    ] {
        let mut policy = source.clone();
        let (parent, name) = pointer.rsplit_once('/').ok_or("missing pointer")?;
        policy.pointer_mut(parent).ok_or("missing policy field")?[name] = value;
        let prepared = prepare(&policy, &mut request)?;
        assert_eq!(
            prepared
                .solve_values(
                    request["events"].as_array().ok_or("events")?,
                    request["evaluation_time"].as_str().ok_or("time")?,
                )
                .err()
                .ok_or("unsupported direct quote")?
                .code(),
            "OUT_OF_PROFILE",
            "{pointer}"
        );
        assert_eq!(
            prepared
                .prepare_requests()
                .err()
                .ok_or("unsupported activation")?
                .code(),
            "OUT_OF_PROFILE",
            "{pointer}"
        );
        assert_eq!(
            prepared
                .solve_request(&serde_json::to_vec(&request)?)
                .err()
                .ok_or("unsupported solve")?
                .code(),
            "OUT_OF_PROFILE",
            "{pointer}"
        );
    }
    Ok(())
}

#[test]
fn zone_priced_tickets_require_one_declared_coverage_set() -> Result<()> {
    let activate = |policy: &Value| -> Result<_> {
        let compiled = policy_core::compile_json(&serde_json::to_vec(policy)?)?;
        Ok(PreparedPolicy::new(&compiled).and_then(|p| p.prepare_requests()))
    };
    let mut policy = read(DAY, "policy.json")?;
    let mut row = json!({"zone_ids":["A","B"],"price":{"currency":"EUR","amount_minor":800}});
    policy["price_schedules"][1]["base"] = json!({
        "kind":"zone", "zone_selection":"highest_zone", "zone_prices":[row]
    });
    activate(&policy)??;
    // A bus in C must not remove the AB pass as an option on the same day.
    let buses = json!({"mode_ids":["bus"]});
    policy["products"][2]["eligibility"] = buses.clone();
    assert_eq!(
        activate(&policy)?.err().ok_or("unbounded pass")?.code(),
        "OUT_OF_PROFILE"
    );

    // Equal AB and BC prices do not make a single transferable ABC ticket.
    let mut policy = read(CAP, "policy.json")?;
    row["zone_ids"] = json!(["B", "C"]);
    row["price"]["amount_minor"] = json!(320);
    policy["price_schedules"][0]["base"]["zone_prices"][1] = row;
    policy["products"][0]["eligibility"] = buses.clone();
    policy["products"][1]["eligibility"] = buses.clone();
    policy["caps"][0]["eligibility"]["benefit_scope"] = buses;
    assert_eq!(
        activate(&policy)?.err().ok_or("unbounded transfer")?.code(),
        "OUT_OF_PROFILE"
    );
    Ok(())
}

#[test]
fn zero_transfer_limit_prices_each_boarding_under_the_cap() -> Result<()> {
    let (mut source, mut request) = inputs("CF-SYS-HSL/ab-transfer")?;
    source["products"][0]["eligibility"]["zone_ids"] = json!(["A", "B", "C"]);
    source["journey_rules"]["transfers"][0]["maximum_transfers"] = json!(0);
    request["events"][1]["service"]["zone_refs"] = json!(["A", "B", "C"]);
    let disabled = decision(&prepare(&source, &mut request)?, &request)?;
    source["journey_rules"]["transfers"] = json!([]);
    let absent = decision(&prepare(&source, &mut request)?, &request)?;
    assert_eq!(disabled["plan"], absent["plan"]);
    assert_eq!(disabled["ledger_delta"], absent["ledger_delta"]);
    assert_eq!(total(&disabled), 320 + 440);
    Ok(())
}

#[test]
fn a_purchased_single_can_cross_the_service_day_boundary() -> Result<()> {
    let (policy, mut request) = fixture("CF-SYS-HSL/ab-transfer")?;
    request["events"][0]["occurred_at"] = json!("2026-06-10T04:00:00+03:00");
    request["events"][1]["occurred_at"] = json!("2026-06-10T04:45:00+03:00");
    let decision = decision(&policy, &request)?;
    assert_eq!(total(&decision), 320);
    assert_eq!(decision["plan"][1]["action"], "reuse:HSL_TRANSFER");
    Ok(())
}

#[test]
fn wider_grant_needs_a_qualifying_purchase_in_the_same_period() -> Result<()> {
    let (policy, mut request) = fixture("CF-SYS-HSL/cap-before-transfer")?;
    let solve = |request: &Value| policy.solve_request(request.to_string().as_bytes());
    request["events"][3]["service"]["zone_refs"] = json!(["A", "B", "C"]);
    // The benefit is no longer active at 04:40 and the AB ticket cannot cover C.
    assert_eq!(
        solve(&request).err().ok_or("expired grant")?.code(),
        "EVENT_INVALID"
    );
    request["events"][3]["occurred_at"] = json!("2026-06-11T04:25:00+03:00");
    let decision: Value = serde_json::from_slice(&solve(&request)?)?;
    assert_eq!(decision["plan"][2]["action"], "purchase:AB_SINGLE:clipped");
    assert_eq!(decision["plan"][3]["action"], "use:DAY_COVERAGE");
    assert_eq!(total(&decision), 800);
    request["events"]
        .as_array_mut()
        .ok_or("missing events")?
        .remove(0);
    assert_eq!(
        solve(&request).err().ok_or("unearned grant")?.code(),
        "EVENT_INVALID"
    );
    Ok(())
}

#[test]
fn capped_transfer_ties_use_the_earliest_purchase_sequence() -> Result<()> {
    let (policy, mut request) = fixture("CF-SYS-HSL/cap-before-transfer")?;
    for (event, at) in request["events"]
        .as_array_mut()
        .ok_or("missing events")?
        .iter_mut()
        .zip(["06:00", "07:00", "08:00", "09:00"])
    {
        event["occurred_at"] = json!(format!("2026-06-10T{at}:00+03:00"));
    }
    // Four rides one hour apart require two tickets. Remove the last ride
    // to produce a tie between starting the second at 07:00 or 08:00.
    request["events"]
        .as_array_mut()
        .ok_or("missing events")?
        .pop();
    let decision = decision(&policy, &request)?;
    assert_eq!(decision["plan"][1]["action"], "purchase:AB_SINGLE");
    assert_eq!(decision["plan"][2]["action"], "reuse:HSL_TRANSFER");
    assert_eq!(total(&decision), 640);
    Ok(())
}

#[test]
fn one_ticket_covers_a_full_batch_under_a_high_cap() -> Result<()> {
    let (mut source, mut request) = inputs(CAP)?;
    source["journey_rules"]["transfers"][0]["maximum_transfers"] = json!(127);
    source["caps"][0]["threshold"]["value"] = json!(1_000_000);
    let prepared = prepare(&source, &mut request)?;
    request["events"] = (0..128)
        .map(|i| {
            let mut event = request["events"][0].clone();
            event["event_id"] = json!(format!("evt_{i}"));
            event["source"]["source_sequence"] = json!(i);
            event
        })
        .collect();
    let decision = decision(&prepared, &request)?;
    assert_eq!(total(&decision), 320);
    let steps = decision["plan"].as_array().ok_or("missing plan")?;
    assert_eq!(steps.len(), 128);
    assert_eq!(steps[0]["action"], "purchase:AB_SINGLE");
    assert!(steps[1..]
        .iter()
        .all(|step| step["action"] == "reuse:HSL_TRANSFER"));
    Ok(())
}

#[test]
fn intersecting_day_passes_link_each_charge_to_its_purchase() -> Result<()> {
    let (mut source, mut request) = inputs("CF-SYS-HSL/overlapping-pass-single")?;
    let products = source["products"]
        .as_array_mut()
        .ok_or("missing products")?;
    products.retain(|p| p["kind"] == "pass");
    products[1]["eligibility"]["zone_ids"] = json!(["B", "C"]);
    let prepared = prepare(&source, &mut request)?;
    let events = request["events"].as_array_mut().ok_or("missing events")?;
    events.truncate(3);
    for (event, zone) in events.iter_mut().zip(["B", "A", "C"]) {
        event["service"]["zone_refs"] = json!([zone]);
    }
    let decision = decision(&prepared, &request)?;
    assert_eq!(total(&decision), 800 + 1250);
    for (index, product) in [(0, "AB_DAY"), (2, "ABC_DAY")] {
        let debit = &decision["ledger_delta"][index];
        let step = &decision["plan"][index];
        assert_eq!(step["action"], format!("purchase:{product}"));
        assert_eq!(step["event_ids"], debit["event_ids"]);
        assert_eq!(debit["details"]["product_ref"], product);
        assert_eq!(debit["details"]["obligation_ref"], step["obligation_ref"]);
    }
    Ok(())
}

#[test]
fn reassigned_zone_ticket_cannot_keep_an_ambiguous_price() -> Result<()> {
    let (mut policy, mut request) = inputs(DAY)?;
    let products = policy["products"]
        .as_array_mut()
        .ok_or("missing products")?;
    products.retain(|p| p["id"] == "ABC_SINGLE" || p["id"] == "AB_DAY");
    products[1]["eligibility"]["zone_ids"] = json!(["A", "C"]);
    policy["price_schedules"][0]["base"]["zone_prices"][1]["zone_ids"] = json!(["B", "C"]);
    policy["price_schedules"][1]["base"]["price"]["amount_minor"] = json!(250);
    let prepared = prepare(&policy, &mut request)?;
    let events = request["events"].as_array_mut().ok_or("missing events")?;
    events.truncate(3);
    for (event, (zone, minute)) in events
        .iter_mut()
        .zip([("B", "00"), ("A", "20"), ("C", "40")])
    {
        event["service"]["zone_refs"] = json!([zone]);
        event["occurred_at"] = json!(format!("2026-06-10T08:{minute}:00+03:00"));
    }
    // The day pass owns A and C. B alone has two conflicting narrowest rows.
    let error = prepared
        .solve_request(&serde_json::to_vec(&request)?)
        .err()
        .ok_or("ambiguous B ticket admitted")?;
    assert_eq!(error.code(), "POLICY_INVALID");
    Ok(())
}

#[test]
fn zone_gaps_do_not_suppress_other_products_or_choose_by_row_order() -> Result<()> {
    let (mut policy, mut request) = inputs(DAY)?;
    request["events"]
        .as_array_mut()
        .ok_or("missing events")?
        .truncate(1);
    request["events"][0]["service"]["zone_refs"] = json!(["A", "B", "C"]);
    let rows = policy["price_schedules"][0]["base"]["zone_prices"]
        .as_array_mut()
        .ok_or("missing rows")?;
    rows.pop();
    // Only the ABC day ticket is available to travel in C.
    let result = decision(&prepare(&policy, &mut request)?, &request)?;
    assert_eq!(total(&result), 1250);
    assert_eq!(result["plan"][0]["action"], "purchase:ABC_DAY");

    request["events"][0]["service"]["zone_refs"] = json!(["B"]);
    for amount in [999, 1000] {
        let rows = policy["price_schedules"][0]["base"]["zone_prices"]
            .as_array_mut()
            .ok_or("missing rows")?;
        rows.truncate(1);
        rows.push(json!({"zone_ids":["B","C"],"price":{"currency":"EUR","amount_minor":amount}}));
        let error = prepare(&policy, &mut request)?
            .solve_request(&serde_json::to_vec(&request)?)
            .err()
            .ok_or("ambiguous B price admitted")?;
        assert_eq!(error.code(), "POLICY_INVALID");
    }
    policy["price_schedules"][0]["base"]["zone_prices"]
        .as_array_mut()
        .ok_or("missing rows")?
        .push(json!({"zone_ids":["B"],"price":{"currency":"EUR","amount_minor":270}}));
    let result = decision(&prepare(&policy, &mut request)?, &request)?;
    assert_eq!(total(&result), 270);
    Ok(())
}
