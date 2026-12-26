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
        "CF-SYS-HSL/offline-two-days",
        "CF-SYS-HSL/cap-before-transfer",
        "CF-SYS-HSL/overlapping-zone-transfers",
        "CF-SYS-HSL/overlapping-pass-single",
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
fn repeated_passes_progress_and_flat_debits_keep_causal_ids() -> Result<()> {
    for (case, daily, grants) in [
        ("CF-P01/flat-single", 300, 0),
        ("CF-SYS-HSL/ab-single", 320, 0),
        ("CF-SYS-HSL/ab-day-with-abc-single", 1240, 2),
    ] {
        let (policy, mut request, _) = fixture(case)?;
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
        assert_eq!(
            decision["settlement_instruction"]["amount"]["minor_units"],
            2 * daily
        );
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
fn unsupported_rules_fail_on_activation_and_first_request() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/CF-SYS-HSL/ab-single/policy.json");
    let source: Value = serde_json::from_slice(&fs::read(path)?)?;
    let (_, mut request, _) = fixture("CF-SYS-HSL/ab-single")?;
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
        if pointer == "/products/0/validity_window_id" {
            policy["products"][0]["validity_window_id"] = value;
        } else {
            *policy.pointer_mut(pointer).ok_or("missing policy field")? = value;
        }
        let compiled = policy_core::compile_json(&serde_json::to_vec(&policy)?)?;
        request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
        let prepared = PreparedPolicy::new(&compiled)?;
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
    let read = |case: &str| -> Result<Value> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../conformance/CF-SYS-HSL")
            .join(case)
            .join("policy.json");
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    };
    let activate = |policy: &Value| -> Result<_> {
        let compiled = policy_core::compile_json(&serde_json::to_vec(policy)?)?;
        Ok(PreparedPolicy::new(&compiled).and_then(|p| p.prepare_requests()))
    };
    let mut policy = read("ab-day-with-abc-single")?;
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
    let mut policy = read("ab-single")?;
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
fn a_purchased_single_can_cross_the_service_day_boundary() -> Result<()> {
    let (policy, mut request, _) = fixture("CF-SYS-HSL/ab-transfer")?;
    request["events"][0]["occurred_at"] = json!("2026-06-10T04:00:00+03:00");
    request["events"][1]["occurred_at"] = json!("2026-06-10T04:45:00+03:00");
    let bytes = policy.solve_request(&serde_json::to_vec(&request)?)?;
    let decision: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        320
    );
    assert_eq!(decision["plan"][1]["action"], "reuse:HSL_TRANSFER");
    Ok(())
}

#[test]
fn wider_grant_needs_a_qualifying_purchase_in_the_same_period() -> Result<()> {
    let (policy, mut request, _) = fixture("CF-SYS-HSL/cap-before-transfer")?;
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
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        800
    );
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
    let (policy, mut request, _) = fixture("CF-SYS-HSL/cap-before-transfer")?;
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
    let result = policy.solve_request(&serde_json::to_vec(&request)?)?;
    let decision: Value = serde_json::from_slice(&result)?;
    assert_eq!(decision["plan"][1]["action"], "purchase:AB_SINGLE");
    assert_eq!(decision["plan"][2]["action"], "reuse:HSL_TRANSFER");
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        640
    );
    Ok(())
}

#[test]
fn one_ticket_covers_a_full_batch_under_a_high_cap() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/CF-SYS-HSL/ab-single/policy.json");
    let mut source: Value = serde_json::from_slice(&fs::read(path)?)?;
    source["journey_rules"]["transfers"][0]["maximum_transfers"] = json!(127);
    source["caps"][0]["threshold"]["value"] = json!(1_000_000);
    let compiled = policy_core::compile_json(&serde_json::to_vec(&source)?)?;
    let (_, mut request, _) = fixture("CF-SYS-HSL/ab-single")?;
    request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
    request["events"] = (0..128)
        .map(|i| {
            let mut event = request["events"][0].clone();
            event["event_id"] = json!(format!("evt_{i}"));
            event["source"]["source_sequence"] = json!(i);
            event
        })
        .collect();
    let result = PreparedPolicy::new(&compiled)?.solve_request(&serde_json::to_vec(&request)?)?;
    let decision: Value = serde_json::from_slice(&result)?;
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        320
    );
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/CF-SYS-HSL/overlapping-pass-single/policy.json");
    let mut source: Value = serde_json::from_slice(&fs::read(path)?)?;
    let products = source["products"]
        .as_array_mut()
        .ok_or("missing products")?;
    products.retain(|p| p["kind"] == "pass");
    products[1]["eligibility"]["zone_ids"] = json!(["B", "C"]);
    let compiled = policy_core::compile_json(&serde_json::to_vec(&source)?)?;
    let (_, mut request, _) = fixture("CF-SYS-HSL/overlapping-pass-single")?;
    request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
    let events = request["events"].as_array_mut().ok_or("missing events")?;
    events.truncate(3);
    for (event, zone) in events.iter_mut().zip(["B", "A", "C"]) {
        event["service"]["zone_refs"] = json!([zone]);
    }
    let bytes = PreparedPolicy::new(&compiled)?.solve_request(&serde_json::to_vec(&request)?)?;
    let decision: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        decision["settlement_instruction"]["amount"]["minor_units"],
        800 + 1250
    );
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/CF-SYS-HSL/ab-day-with-abc-single/policy.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(path)?)?;
    let products = policy["products"]
        .as_array_mut()
        .ok_or("missing products")?;
    products.retain(|p| p["id"] == "ABC_SINGLE" || p["id"] == "AB_DAY");
    products[1]["eligibility"]["zone_ids"] = json!(["A", "C"]);
    policy["price_schedules"][0]["base"]["zone_prices"][1]["zone_ids"] = json!(["B", "C"]);
    policy["price_schedules"][1]["base"]["price"]["amount_minor"] = json!(250);
    let compiled = policy_core::compile_json(&serde_json::to_vec(&policy)?)?;
    let (_, mut request, _) = fixture("CF-SYS-HSL/ab-day-with-abc-single")?;
    request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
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
    let error = PreparedPolicy::new(&compiled)?
        .solve_request(&serde_json::to_vec(&request)?)
        .err()
        .ok_or("ambiguous B ticket admitted")?;
    assert_eq!(error.code(), "POLICY_INVALID");
    Ok(())
}

#[test]
fn zone_gaps_do_not_suppress_other_products_or_choose_by_row_order() -> Result<()> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/CF-SYS-HSL/ab-day-with-abc-single/policy.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(source)?)?;
    let (_, mut request, _) = fixture("CF-SYS-HSL/ab-day-with-abc-single")?;
    let solve = |policy: &Value, request: &mut Value| -> Result<_> {
        let compiled = policy_core::compile_json(&serde_json::to_vec(policy)?)?;
        request["compiled_ir_digest"] = json!(compiled.compiled_ir_digest());
        Ok(PreparedPolicy::new(&compiled)?.solve_request(&serde_json::to_vec(request)?))
    };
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
    let result: Value = serde_json::from_slice(&solve(&policy, &mut request)??)?;
    assert_eq!(
        result["settlement_instruction"]["amount"]["minor_units"],
        1250
    );
    assert_eq!(result["plan"][0]["action"], "purchase:ABC_DAY");

    request["events"][0]["service"]["zone_refs"] = json!(["B"]);
    for amount in [999, 1000] {
        let rows = policy["price_schedules"][0]["base"]["zone_prices"]
            .as_array_mut()
            .ok_or("missing rows")?;
        rows.truncate(1);
        rows.push(json!({"zone_ids":["B","C"],"price":{"currency":"EUR","amount_minor":amount}}));
        let error = solve(&policy, &mut request)?
            .err()
            .ok_or("ambiguous B price admitted")?;
        assert_eq!(error.code(), "POLICY_INVALID");
    }
    policy["price_schedules"][0]["base"]["zone_prices"]
        .as_array_mut()
        .ok_or("missing rows")?
        .push(json!({"zone_ids":["B"],"price":{"currency":"EUR","amount_minor":270}}));
    let result: Value = serde_json::from_slice(&solve(&policy, &mut request)??)?;
    assert_eq!(
        result["settlement_instruction"]["amount"]["minor_units"],
        270
    );
    Ok(())
}
