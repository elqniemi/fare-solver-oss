//! M1 policy compiler acceptance tests against the hand-authored CONF-01 corpus.

use std::fmt::Debug;
use std::fs;
use std::path::Path;

use policy_core::{
    compile_json, compile_yaml, CompileError, CompileIssue, CompiledPolicy, IssueKind,
};
use serde_json::{json, Value};

const AUTHORED: &str = include_str!("../../../spec/fixtures/canonical-json/authored-policy.json");
const HSL: &str = include_str!("../../../conformance/CF-SYS-HSL/ab-single/policy.json");

#[track_caller]
fn ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

#[track_caller]
fn rejected(result: Result<CompiledPolicy, CompileError>) -> CompileError {
    match result {
        Ok(_) => panic!("invalid policy unexpectedly compiled"),
        Err(error) => error,
    }
}

fn rejected_policy(value: &Value) -> CompileError {
    rejected(compile_json(&ok(serde_json::to_vec(value))))
}

#[track_caller]
fn issue_at<'a>(error: &'a CompileError, pointer: &str) -> &'a CompileIssue {
    error
        .issues()
        .iter()
        .find(|issue| issue.json_pointer() == pointer)
        .unwrap_or_else(|| panic!("missing issue at {pointer}: {error:?}"))
}

fn golden_value<'a>(fixture: &'a str, key: &str) -> &'a str {
    for line in fixture.lines() {
        if let Some((candidate, value)) = line.split_once('=') {
            if candidate == key {
                return value;
            }
        }
    }
    panic!("missing golden key {key}")
}

#[test]
fn compiles_every_authored_m1_conformance_policy() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    for family in [
        "CF-P01",
        "CF-P02",
        "CF-J03",
        "CF-W01",
        "CF-C05",
        "CF-SYS-HSL",
        "CF-EDGE-TIEBREAK",
        "CF-EDGE-DST",
        "CF-EDGE-REPLAY",
    ] {
        let mut compiled = 0;
        for entry in ok(fs::read_dir(root.join(family))) {
            let case = ok(entry).path();
            if case.is_dir() {
                let policy = ok(compile_json(&ok(fs::read(case.join("policy.json")))));
                let expected = ok(fs::read(case.join("compiled-ir.bin")));
                assert_eq!(policy.ir(), expected, "{}", case.display());
                assert_eq!(ok(CompiledPolicy::from_ir(&expected)), policy);
                compiled += 1;
            }
        }
        assert!(compiled >= 3, "missing CONF-01 cases in {family}");
    }
}

#[test]
fn metadata_loading_rejects_ambiguous_or_incomplete_artifacts() {
    let policy = ok(compile_json(HSL.as_bytes()));
    let ir = ok(std::str::from_utf8(policy.ir()));
    let duplicate = ir.replacen(r#""timezone":"#, r#""timezone":"UTC","timezone":"#, 1);
    rejected(CompiledPolicy::from_ir(duplicate.as_bytes()));
    rejected(CompiledPolicy::from_ir(b"FSIR\0\x01[]"));
    let mut data: Value = ok(policy_core::read_ir(policy.ir()));
    for name in [
        "currency",
        "timezone",
        "tzdb_version",
        "resource_certificate",
        "authored_policy_digest",
    ] {
        let value = data[name].take();
        let mut bytes = policy_core::IR_PREFIX.to_vec();
        ok(serde_json::to_writer(&mut bytes, &data));
        let error = rejected(CompiledPolicy::from_ir(&bytes));
        assert_eq!(
            issue_at(&error, &format!("/{name}")).code(),
            "INVALID_COMPILED_IR"
        );
        data[name] = value;
    }
}

#[test]
fn canonical_authored_digest_is_formatting_invariant() {
    let golden = include_str!("golden/compiler-m1.txt");
    let ordinary = ok(compile_json(AUTHORED.as_bytes()));
    let reformatted = ok(compile_json(include_bytes!(
        "../../../spec/fixtures/canonical-json/authored-policy-reformatted.json",
    )));
    assert_eq!(ordinary, reformatted);
    assert_eq!(
        ordinary.authored_policy_digest(),
        golden_value(golden, "authored_policy_digest")
    );
    assert_eq!(
        ordinary.compiled_ir_digest(),
        golden_value(golden, "compiled_ir_digest")
    );
    assert_eq!(
        ordinary.ir().len().to_string(),
        golden_value(golden, "ir_bytes")
    );
}

#[test]
fn yaml_decodes_to_the_same_policy_data_model() {
    let yaml = br#"
schema_version: "1.0"
policy_id: digest-fixture
currency: EUR
timezone: Europe/Amsterdam
tzdb_version: 2026a
price_schedules:
  - id: flat-fare
    base:
      kind: flat
      price: { amount_minor: 250, currency: EUR }
    composition_precedence: [base, service, dynamic, rider_media_group, promotion]
products:
  - id: SINGLE
    kind: single
    price_schedule_id: flat-fare
    charging_basis: boarding
    priority: 10
    eligibility: { mode_ids: [bus] }
windows: []
caps: []
journey_rules:
  leg_reconstruction: { mode: single_tap, timeout_seconds: 7200, interlining: false }
  transfers: []
  out_of_station_interchanges: []
  incomplete_journey: { action: reject, correction_reopens: false }
  pricing_basis: boarding
  stopover: { maximum_dwell_seconds: 0, on_exceed: split_journey }
embedded_tests:
  - name: one-ride
    evaluation_time: "2026-07-17T12:00:00+02:00"
    events: []
    expected_total: { amount_minor: 250, currency: EUR }
"#;
    assert_eq!(
        ok(compile_yaml(yaml)),
        ok(compile_json(AUTHORED.as_bytes()))
    );
}

#[test]
fn hsl_certificate_is_derived_from_compiled_rules() {
    let policy = ok(compile_json(HSL.as_bytes()));
    let certificate = policy.certificate();
    assert_eq!(certificate.profile(), "real-time-m1");
    assert_eq!(certificate.price_schedule_count(), 1);
    assert_eq!(certificate.product_count(), 2);
    assert_eq!(certificate.zone_price_entry_count(), 2);
    assert_eq!(certificate.window_count(), 1);
    assert_eq!(certificate.cap_count(), 1);
    assert_eq!(certificate.transfer_rule_count(), 1);
    assert_eq!(certificate.grant_action_count(), 1);
    assert_eq!(certificate.max_candidates_per_obligation(), 2);
    assert_eq!(certificate.max_transfer_state_entries(), 4);
    assert_eq!(certificate.max_ledger_entries_per_event(), 3);
    assert!(policy.metadata_json().is_ok());
}

#[test]
fn unsupported_construct_reports_stable_code_pointer_and_taxonomy() {
    let error = rejected(compile_json(include_bytes!(
        "../../../spec/examples/policies/singapore-distance.json",
    )));
    let issue = issue_at(&error, "/price_schedules/0/base/kind");
    assert_eq!(issue.code(), "UNSUPPORTED_FEATURE");
    assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
    assert_eq!(issue.taxonomy_id(), Some("P-04"));
    let json = ok(error.to_json());
    assert!(json.contains("\"error\":\"policy_compile_failed\""));
    assert!(json.contains("\"json_pointer\":\"/price_schedules/0/base/kind\""));
}

#[test]
fn malformed_numeric_and_duplicate_inputs_fail_loudly() {
    let text = AUTHORED;
    let duplicate = text.replacen(
        "\"policy_id\": \"digest-fixture\",",
        "\"policy_id\": \"digest-fixture\",\n  \"policy_id\": \"duplicate\",",
        1,
    );
    let floating = text.replacen("\"amount_minor\": 250", "\"amount_minor\": 2.5", 1);
    let too_large = text.replacen("250", "9007199254740992", 1);
    for source in [duplicate, floating, too_large] {
        for error in [
            rejected(compile_json(source.as_bytes())),
            rejected(compile_yaml(source.as_bytes())),
        ] {
            assert_eq!(error.issues()[0].code(), "INVALID_SOURCE");
        }
    }
}

#[test]
fn complete_policy_schema_is_enforced_before_profile_validation() {
    let mut value: Value = ok(serde_json::from_str(HSL));
    value["embedded_tests"][0] = Value::Null;
    value["products"][0]["bogus"] = json!(1);
    value["products"][0]["kind"] = json!("bogus");
    value["products"][0]["eligibility"]["zone_ids"] = json!(["B", "B"]);
    value["products"][0]["id"] = json!("bad id");
    value["price_schedules"][0]["base"]["zone_prices"][0]["price"]["amount_minor"] = json!(-1);
    value["journey_rules"]["transfers"][0]["duration_seconds"] = json!(0);
    value["windows"][0]["start_local_time"] = json!("25:59");
    value["currency"] = json!("eur");
    let error = rejected_policy(&value);
    for pointer in [
        "/embedded_tests/0",
        "/products/0/bogus",
        "/products/0/kind",
        "/products/0/eligibility/zone_ids",
        "/products/0/id",
        "/price_schedules/0/base/zone_prices/0/price/amount_minor",
        "/journey_rules/transfers/0/duration_seconds",
        "/windows/0/start_local_time",
        "/currency",
    ] {
        let issue = issue_at(&error, pointer);
        assert_eq!(issue.code(), "POLICY_SCHEMA_VIOLATION");
        assert_eq!(issue.kind(), IssueKind::InvalidPolicy);
        assert_eq!(issue.taxonomy_id(), None);
    }
}

#[test]
fn conditional_schema_requirements_report_the_missing_field() {
    for (source, parent, field) in [
        (AUTHORED, "/price_schedules/0/base", "price"),
        (HSL, "/price_schedules/0/base", "zone_selection"),
        (HSL, "/price_schedules/0/base", "zone_prices"),
        (HSL, "/products/1", "validity_window_id"),
        (HSL, "/windows/0", "start_local_time"),
        (HSL, "/caps/0/on_reach", "product_id"),
        (HSL, "/journey_rules/transfers/0/discount", "price"),
    ] {
        let mut policy: Value = ok(serde_json::from_str(source));
        let removed = policy
            .pointer_mut(parent)
            .and_then(Value::as_object_mut)
            .and_then(|object| object.remove(field));
        assert!(removed.is_some(), "missing fixture field {parent}/{field}");
        let error = rejected_policy(&policy);
        let issue = issue_at(&error, &format!("{parent}/{field}"));
        assert_eq!(issue.code(), "POLICY_SCHEMA_VIOLATION");
    }
}

#[test]
fn yaml_tags_and_non_string_mapping_keys_are_rejected_at_decode() {
    let text = AUTHORED;
    let tagged = text.replacen(
        "\"evaluation_time\": \"",
        "\"evaluation_time\": !!timestamp \"",
        1,
    );
    let non_string_key = text.replacen(
        "\"schema_version\":",
        "1: \"invalid\", \"schema_version\":",
        1,
    );

    for source in [tagged, non_string_key] {
        let error = rejected(compile_yaml(source.as_bytes()));
        assert_eq!(error.issues().len(), 1);
        assert_eq!(error.issues()[0].code(), "INVALID_SOURCE");
        assert_eq!(error.issues()[0].kind(), IssueKind::InvalidPolicy);
    }
}

#[test]
fn every_unsupported_product_kind_reports_its_taxonomy() {
    let original: Value = ok(serde_json::from_str(AUTHORED));
    let cases = [
        ("supplement", "P-06", None),
        (
            "bundle",
            "P-18",
            Some(json!({
                "balance_terms": {"kind": "ride_bundle", "initial_units": 10, "units_per_use": 1}
            })),
        ),
        (
            "stored_value",
            "P-18",
            Some(json!({
                "balance_terms": {"kind": "stored_value", "initial_units": 10, "units_per_use": 1}
            })),
        ),
        (
            "group",
            "P-13",
            Some(json!({
                "group_terms": {"minimum_slots": 1, "maximum_slots": 4, "pricing": "fixed_group"}
            })),
        ),
        (
            "penalty",
            "P-16",
            Some(json!({
                "penalty_terms": {"reason": "inspection", "price_schedule_id": "flat-fare"}
            })),
        ),
        (
            "through_fare",
            "P-20",
            Some(json!({"through_operator_ids": ["OPERATOR"]})),
        ),
    ];

    for (kind, taxonomy, extra) in cases {
        let mut value = original.clone();
        value["products"][0]["kind"] = json!(kind);
        if let Some(extra) = extra {
            let object = value["products"][0]
                .as_object_mut()
                .unwrap_or_else(|| panic!("fixture product is not an object"));
            let extra = extra
                .as_object()
                .unwrap_or_else(|| panic!("test extra is not an object"));
            object.extend(extra.clone());
        }
        let error = rejected_policy(&value);
        let issue = issue_at(&error, "/products/0/kind");
        assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
        assert_eq!(issue.taxonomy_id(), Some(taxonomy));
    }
}

#[test]
fn unsupported_matcher_selectors_report_their_taxonomies() {
    let original: Value = ok(serde_json::from_str(AUTHORED));
    let cases = [
        ("operator_ids", json!(["OP"]), "P-20"),
        ("network_ids", json!(["NETWORK"]), "P-20"),
        ("route_ids", json!(["ROUTE"]), "P-07"),
        ("service_classes", json!(["EXPRESS"]), "P-07"),
        ("rider_category_ids", json!(["ADULT"]), "P-12"),
        ("media_ids", json!(["CARD"]), "P-14"),
        ("directions", json!(["inbound"]), "P-09"),
    ];

    for (selector, selector_value, taxonomy) in cases {
        let mut value = original.clone();
        value["products"][0]["eligibility"][selector] = selector_value;
        let pointer = format!("/products/0/eligibility/{selector}");
        let error = rejected_policy(&value);
        let issue = issue_at(&error, &pointer);
        assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
        assert_eq!(issue.taxonomy_id(), Some(taxonomy));
    }
}

#[test]
fn cap_benefit_scope_product_references_are_validated() {
    let mut value: Value = ok(serde_json::from_str(HSL));
    value["caps"][0]["eligibility"]["benefit_scope"] = json!({"product_ids": ["MISSING"]});
    let error = rejected_policy(&value);
    let issue = issue_at(&error, "/caps/0/eligibility/benefit_scope/product_ids/0");
    assert_eq!(issue.code(), "UNKNOWN_REFERENCE");
    assert_eq!(issue.kind(), IssueKind::InvalidPolicy);
    assert_eq!(issue.taxonomy_id(), Some("C-07"));
}

#[test]
fn certificate_overflow_fails_loudly() {
    let mut value: Value = ok(serde_json::from_str(HSL));
    value["journey_rules"]["transfers"][0]["maximum_transfers"] = json!(u32::MAX);
    let error = rejected_policy(&value);
    assert_eq!(error.issues().len(), 1);
    assert_eq!(error.issues()[0].code(), "RESOURCE_CERTIFICATE_OVERFLOW");
    assert_eq!(error.issues()[0].kind(), IssueKind::InvalidPolicy);
    assert_eq!(error.issues()[0].taxonomy_id(), Some("G-03"));
}

#[test]
fn semantic_reference_and_currency_failures_keep_exact_pointers() {
    let mut value: Value = ok(serde_json::from_str(AUTHORED));
    value["products"][0]["price_schedule_id"] = json!("missing");
    value["price_schedules"][0]["base"]["price"]["currency"] = json!("USD");
    let error = rejected_policy(&value);
    let pointers: Vec<&str> = error
        .issues()
        .iter()
        .map(policy_core::CompileIssue::json_pointer)
        .collect();
    assert_eq!(
        pointers,
        [
            "/price_schedules/0/base/price/currency",
            "/products/0/price_schedule_id"
        ]
    );
}

#[test]
fn zone_prices_sort_by_canonical_entry_bytes_and_reject_duplicate_selectors() {
    let mut value: Value = ok(serde_json::from_str(HSL));
    value["price_schedules"][0]["base"]["zone_prices"] = json!([
        {"zone_ids": ["B", "A"], "price": {"amount_minor": 2, "currency": "EUR"}},
        {"zone_ids": ["C"], "price": {"amount_minor": 10, "currency": "EUR"}},
    ]);
    let policy = ok(compile_json(&ok(serde_json::to_vec(&value))));
    let ir: Value = ok(serde_json::from_slice(&policy.ir()[6..]));
    let prices = &ir["price_schedules"][0]["base"]["zone_prices"];
    assert_eq!(prices[0]["zone_ids"], json!(["C"]));
    assert_eq!(prices[1]["zone_ids"], json!(["A", "B"]));

    value["price_schedules"][0]["base"]["zone_prices"][1]["zone_ids"] = json!(["A", "B"]);
    let error = rejected_policy(&value);
    assert_eq!(
        issue_at(&error, "/price_schedules/0/base/zone_prices/1").code(),
        "DUPLICATE_ZONE_PRICE"
    );
}

#[test]
fn optional_matchers_keep_canonical_field_and_selector_order() {
    let mut value: Value = ok(serde_json::from_str(HSL));
    value["products"][0]["eligibility"] = json!({
        "zone_ids": ["B", "A"],
        "mode_ids": ["rail", "bus"],
        "product_ids": ["DAY_COVERAGE", "AB_SINGLE"],
    });
    let policy = ok(compile_json(&ok(serde_json::to_vec(&value))));
    let bytes = &policy.ir()[6..];
    let ir: Value = ok(serde_json::from_slice(bytes));
    assert_eq!(
        ir["products"][0]["eligibility"],
        json!({
            "mode_ids": ["bus", "rail"],
            "product_ids": ["AB_SINGLE", "DAY_COVERAGE"],
            "zone_ids": ["A", "B"],
        })
    );
    // All FSIR keys are ASCII, so serde_json's sorted map gives the JCS field order.
    assert_eq!(ok(serde_json::to_vec(&ir)), bytes);
}
