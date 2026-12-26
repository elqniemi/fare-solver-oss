//! Executable M1 corpus equality tests for the assembled engine.

#![cfg(feature = "compiler")]

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

#[test]
fn complete_m1_corpus_executes_from_policy_and_events() -> Result<(), Box<dyn Error>> {
    let mut cases = Vec::new();
    for family in fs::read_dir(corpus())? {
        let family = family?;
        let family_name = family.file_name().to_string_lossy().into_owned();
        if !family_name.starts_with("CF-") {
            continue;
        }
        for entry in fs::read_dir(family.path())? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let directory = entry.path();
            cases.push(directory.clone());
            let read = |file: &str| fs::read(directory.join(file));
            let manifest: Value = serde_json::from_slice(&read("case.json")?)?;
            let actual = fare_solver_engine::solve_authored_json(
                &read("policy.json")?,
                &read("compiled-ir.bin")?,
                &read("events.json")?,
                manifest["evaluation_at"]
                    .as_str()
                    .ok_or("evaluation_at is absent")?,
            )?;
            let expected: Value = serde_json::from_slice(&read("expected-decision.json")?)?;
            assert_eq!(
                actual,
                serde_json::to_vec(&expected)?,
                "{}",
                directory.display()
            );
        }
    }
    assert!(cases.contains(&corpus().join("CF-P01/flat-single")));
    assert!(cases.contains(&corpus().join("CF-J01/imported-entitlement")));
    Ok(())
}

#[test]
fn raw_ir_rejects_mismatched_policy_identity() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-P01/flat-single");
    let error = fare_solver_engine::solve_ir(
        &fs::read(directory.join("compiled-ir.bin"))?,
        &format!("sha256:{}", "0".repeat(64)),
        &fs::read(directory.join("events.json"))?,
        "2026-03-10T10:00:00Z",
    )
    .err()
    .ok_or("accepted wrong policy digest")?;
    assert_eq!(error.code(), "POLICY_DIGEST_MISMATCH");
    Ok(())
}

#[test]
fn deduplication_compares_all_event_fields() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-P01/flat-single");
    let policy = policy_core::compile_json(&fs::read(directory.join("policy.json"))?)?;
    let mut events: Vec<Value> = serde_json::from_slice(&fs::read(directory.join("events.json"))?)?;
    let solve =
        |bytes: &[u8]| fare_solver_engine::solve_json(&policy, bytes, "2026-03-10T10:00:00Z");
    let single = solve(&serde_json::to_vec(&events)?)?;
    events.push(events[0].clone());
    assert_eq!(single, solve(&serde_json::to_vec(&events)?)?);
    events[1]["credential_ref"] = "cred_test_other".into();
    let error = solve(&serde_json::to_vec(&events)?)
        .err()
        .ok_or("accepted conflicting duplicate")?;
    assert_eq!(error.code(), "EVENT_ID_COLLISION");
    Ok(())
}

#[test]
fn single_tap_replay_never_bills_an_inspection_or_a_source_collision() -> Result<(), Box<dyn Error>>
{
    let path = corpus().join("CF-P01/flat-single");
    let compiled = policy_core::compile_json(&fs::read(path.join("policy.json"))?)?;
    let engine = fare_solver_engine::PreparedPolicy::new(&compiled)?;
    let rejected = |events: &[Value]| {
        engine
            .solve_values(events, "2026-03-10T12:00:00Z")
            .err()
            .ok_or("unexpected debit")
    };
    let inspection: Value = serde_json::from_str(include_str!(
        "../../../spec/examples/events/valid/04-inspection.json"
    ))?;
    assert_eq!(rejected(&[inspection])?.code(), "OUT_OF_PROFILE");
    let mut events: Vec<Value> = serde_json::from_slice(&fs::read(path.join("events.json"))?)?;
    events.push(events[0].clone());
    events[1]["event_id"] = "evt_different".into();
    assert_eq!(rejected(&events)?.code(), "EVENT_INVALID");
    events[0]["event_data"]["kind"] = "inspection".into();
    assert_eq!(rejected(&events[..1])?.code(), "EVENT_INVALID");
    Ok(())
}

#[test]
fn import_is_one_valid_grant_after_deduplication() -> Result<(), Box<dyn Error>> {
    let path = corpus().join("CF-J01/imported-entitlement");
    let policy = fs::read(path.join("policy.json"))?;
    let ir = fs::read(path.join("compiled-ir.bin"))?;
    let execute = |events: &[Value]| {
        fare_solver_engine::solve_authored_json(
            &policy,
            &ir,
            serde_json::json!(events).to_string().as_bytes(),
            "2026-03-10T10:00:00Z",
        )
    };
    let mut events: Vec<Value> = serde_json::from_slice(&fs::read(path.join("events.json"))?)?;
    events.push(events[0].clone());
    assert_eq!(execute(&events)?, execute(&events[..1])?);
    events[1]["event_id"] = "evt_second_import".into();
    events[1]["source"]["source_sequence"] = 2.into();
    let error = execute(&events).err().ok_or("ignored a second import")?;
    assert_eq!(error.code(), "OUT_OF_PROFILE");

    let flat = corpus().join("CF-P01/flat-single");
    let compiled = policy_core::compile_json(&fs::read(flat.join("policy.json"))?)?;
    let fare: Vec<Value> = serde_json::from_slice(&fs::read(flat.join("events.json"))?)?;
    events[1] = fare[0].clone();
    events[1]["account_ref"] = events[0]["account_ref"].clone();
    let engine = fare_solver_engine::PreparedPolicy::new(&compiled)?;
    let mixed = engine.solve_values(&events, "2026-03-10T10:00:00Z");
    assert_eq!(
        mixed.err().ok_or("ignored an import")?.code(),
        "OUT_OF_PROFILE"
    );
    for end in ["bad", "2026-02-28T23:00:00Z", "2026-03-01T00:01:00+02:00"] {
        events[0]["event_data"]["valid_until"] = end.into();
        let error = execute(&events[..1])
            .err()
            .ok_or("accepted an invalid interval")?;
        assert_eq!(error.code(), "EVENT_INVALID");
    }
    Ok(())
}

#[test]
fn a_replayed_reversal_can_only_credit_its_debit_once() -> Result<(), Box<dyn Error>> {
    let path = corpus().join("CF-EDGE-REPLAY/adversarial-reversal");
    let policy = policy_core::compile_json(&fs::read(path.join("policy.json"))?)?;
    let prepared = fare_solver_engine::PreparedPolicy::new(&policy)?;
    let mut events: Vec<Value> = serde_json::from_slice(&fs::read(path.join("events.json"))?)?;
    events.push(events[1].clone());
    let solve = |values: &[Value]| prepared.solve_values(values, "2026-03-10T10:00:00Z");
    assert_eq!(solve(&events)?.to_json()?, solve(&events[..2])?.to_json()?);
    events[2]["event_id"] = Value::from("evt_other_reversal");
    events[2]["source"]["source_sequence"] = Value::from(3);
    for history in [&events, &events.iter().rev().cloned().collect()] {
        assert_eq!(
            solve(history).err().ok_or("credited a debit twice")?.code(),
            "EVENT_INVALID"
        );
    }
    events[1]["occurred_at"] = "2026-03-10T07:59:59Z".into();
    let future = solve(&events[..2])
        .err()
        .ok_or("reversed a future purchase")?;
    assert_eq!(future.code(), "EVENT_INVALID");
    Ok(())
}

#[test]
fn a_credit_cannot_leave_dependent_coverage_in_place() -> Result<(), Box<dyn Error>> {
    let original = corpus().join("CF-EDGE-REPLAY/adversarial-reversal/events.json");
    let source: Vec<Value> = serde_json::from_slice(&fs::read(original)?)?;
    for case in [
        "ab-transfer",
        "ab-day-with-abc-single",
        "adversarial-cap-grant",
    ] {
        let path = corpus().join("CF-SYS-HSL").join(case);
        let policy = policy_core::compile_json(&fs::read(path.join("policy.json"))?)?;
        let mut events: Vec<Value> = serde_json::from_slice(&fs::read(path.join("events.json"))?)?;
        let mut reversal = source[1].clone();
        reversal["account_ref"] = events[0]["account_ref"].clone();
        reversal["event_data"]["target_event_id"] = events[0]["event_id"].clone();
        reversal["occurred_at"] = "2026-06-11T00:00:00Z".into();
        reversal["source"]["source_sequence"] = 20.into();
        events.push(reversal);
        let result = fare_solver_engine::PreparedPolicy::new(&policy)?
            .solve_values(&events, "2026-06-11T00:00:00Z");
        assert_eq!(
            result.err().ok_or("issued partial refund")?.code(),
            "OUT_OF_PROFILE",
            "{case}"
        );
    }
    Ok(())
}

#[test]
fn raw_events_reject_ambiguous_json_before_replay() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-P01/flat-single");
    let policy = policy_core::compile_json(&fs::read(directory.join("policy.json"))?)?;
    let events = fs::read_to_string(directory.join("events.json"))?;
    for (field, prefix) in [
        ("event_id", r#""event_id":"shadow","#),
        ("source_sequence", r#""source_sequence":0,"#),
        ("event_id", r#""unexpected":0.1,"#),
        ("event_id", r#""unexpected":9007199254740992,"#),
    ] {
        let name = format!(r#""{field}""#);
        let bad = events.replacen(&name, &format!("{prefix}{name}"), 1);
        let error = fare_solver_engine::solve_json(&policy, bad.as_bytes(), "2026-03-10T10:00:00Z")
            .err()
            .ok_or("ambiguous input was priced")?;
        assert_eq!(error.code(), "EVENT_INVALID", "{prefix}");
    }
    Ok(())
}

#[test]
fn raw_ir_rejects_ambiguous_product_kinds() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-SYS-HSL/ab-single");
    let mut ir = fs::read(directory.join("compiled-ir.bin"))?;
    let mut body: Value = serde_json::from_slice(&ir[6..])?;
    body["products"][1]["id"] = body["products"][0]["id"].clone();
    ir.truncate(6);
    serde_json::to_writer(&mut ir, &body)?;
    let error = fare_solver_engine::solve_ir(
        &ir,
        body["authored_policy_digest"]
            .as_str()
            .ok_or("missing digest")?,
        &fs::read(directory.join("events.json"))?,
        "2026-03-10T10:00:00Z",
    )
    .err()
    .ok_or("accepted ambiguous product IDs")?;
    assert_eq!(error.code(), "POLICY_INVALID");
    Ok(())
}

#[test]
fn raw_ir_rejects_invalid_fares_and_bounds_at_load() -> Result<(), Box<dyn Error>> {
    let source = fs::read(corpus().join("CF-SYS-HSL/ab-single/compiled-ir.bin"))?;
    let root: Value = serde_json::from_slice(&source[6..])?;
    for (field, invalid) in [
        ("/currency", Value::from("eur")),
        ("/transfers/0/duration_seconds", Value::from(0)),
        ("/products/0/eligibility", serde_json::json!({})),
        ("/products/1/eligibility/zone_ids", serde_json::json!([])),
        ("/caps/0/eligibility/accrual_scope", serde_json::json!({})),
        (
            "/price_schedules/0/base/zone_prices/0/zone_ids",
            serde_json::json!(["A", "A", "B", "B"]),
        ),
        (
            "/price_schedules/0/base/zone_prices/0/zone_ids",
            serde_json::json!(["B", "A"]),
        ),
        (
            "/price_schedules/0/base/zone_prices/0/zone_ids",
            serde_json::json!([]),
        ),
        (
            "/price_schedules/0/base/zone_selection",
            Value::from("cheapest"),
        ),
        ("/price_schedules/0/base/kind", Value::from("flat")),
        (
            "/resource_certificate/max_transfer_state_entries",
            Value::from(1),
        ),
        (
            "/resource_certificate/max_candidates_per_obligation",
            Value::from(99),
        ),
        (
            "/resource_certificate/zone_price_entry_count",
            Value::from(0),
        ),
        ("/resource_certificate/profile", Value::from("unknown")),
        ("/products/1/price_schedule_id", Value::from("absent")),
        ("/caps/0/metric", Value::from("rides")),
        ("/caps/0/on_reach/kind", Value::from("block")),
        ("/caps/0/threshold/kind", Value::from("tiered")),
        ("/caps/0/scope", Value::Null),
        ("/caps/0/scope/kind", Value::from("rider")),
        ("/caps/0/accrual_basis", Value::Null),
        ("/caps/0/accrual_basis/include_penalties", Value::Bool(true)),
        ("/caps/0/threshold/value", Value::from(-5)),
        (
            "/price_schedules/0/base/zone_prices/0/price/amount_minor",
            Value::from(-1),
        ),
        ("/transfers/0/discount/price/currency", Value::from("USD")),
        (
            "/price_schedules/0/base/zone_prices/1/price/amount_minor",
            Value::from(1_i64 << 53),
        ),
    ] {
        let mut data = root.clone();
        *data.pointer_mut(field).ok_or("missing field")? = invalid;
        let mut ir = source[..6].to_vec();
        serde_json::to_writer(&mut ir, &data)?;
        let policy = policy_core::CompiledPolicy::from_ir(&ir)?;
        let error = fare_solver_engine::PreparedPolicy::new(&policy)
            .err()
            .ok_or("bad amount admitted")?;
        assert_eq!(error.code(), "POLICY_INVALID", "{field}");
    }
    Ok(())
}

#[test]
fn summed_fares_must_fit_the_canonical_integer_range() -> Result<(), Box<dyn Error>> {
    let directory = corpus().join("CF-P01/flat-two-boardings");
    let mut source: Value = serde_json::from_slice(&fs::read(directory.join("policy.json"))?)?;
    source["price_schedules"][0]["base"]["price"]["amount_minor"] = Value::from(1_i64 << 52);
    let policy = policy_core::compile_json(&serde_json::to_vec(&source)?)?;
    let error = fare_solver_engine::solve_json(
        &policy,
        &fs::read(directory.join("events.json"))?,
        "2026-06-11T00:00:00Z",
    )
    .err()
    .ok_or("noncanonical total admitted")?;
    assert_eq!(error.code(), "ARITHMETIC_OVERFLOW");
    Ok(())
}
