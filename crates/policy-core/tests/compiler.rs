//! M1 policy compiler acceptance tests against the hand-authored CONF-01 corpus.

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};

use policy_core::{compile_json, compile_yaml, IssueKind};

fn ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: impl AsRef<Path>) -> Vec<u8> {
    match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => panic!("fixture read failed: {error}"),
    }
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
    let root = repository().join("conformance");
    let families = [
        "CF-P01",
        "CF-P02",
        "CF-J03",
        "CF-W01",
        "CF-C05",
        "CF-SYS-HSL",
        "CF-EDGE-TIEBREAK",
    ];
    let mut compiled = 0_usize;
    for family in families {
        let directory = match fs::read_dir(root.join(family)) {
            Ok(directory) => directory,
            Err(error) => panic!("family read failed: {error}"),
        };
        for entry in directory {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => panic!("case read failed: {error}"),
            };
            let policy_path = entry.path().join("policy.json");
            if !policy_path.is_file() {
                continue;
            }
            let policy = ok(compile_json(&read(&policy_path)));
            assert!(policy.ir().starts_with(b"FSIR\0\x01"));
            assert_eq!(policy.authored_policy_digest().len(), 71);
            assert_eq!(policy.compiled_ir_digest().len(), 71);
            compiled += 1;
        }
    }
    assert_eq!(compiled, 21);
}

#[test]
fn canonical_authored_digest_is_formatting_invariant() {
    let golden = include_str!("golden/compiler-m1.txt");
    let fixtures = repository().join("spec/fixtures/canonical-json");
    let ordinary = ok(compile_json(&read(fixtures.join("authored-policy.json"))));
    let reformatted = ok(compile_json(&read(
        fixtures.join("authored-policy-reformatted.json"),
    )));
    assert_eq!(
        ordinary.authored_policy_digest(),
        golden_value(golden, "authored_policy_digest")
    );
    assert_eq!(
        ordinary.authored_policy_digest(),
        reformatted.authored_policy_digest()
    );
    assert_eq!(ordinary.ir(), reformatted.ir());
    assert_eq!(
        ordinary.compiled_ir_digest(),
        reformatted.compiled_ir_digest()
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
    let json = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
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
    let from_json = ok(compile_json(&json));
    let from_yaml = ok(compile_yaml(yaml));
    assert_eq!(
        from_yaml.authored_policy_digest(),
        from_json.authored_policy_digest()
    );
    assert_eq!(from_yaml.ir(), from_json.ir());
}

#[test]
fn hsl_certificate_is_derived_from_compiled_rules() {
    let policy = ok(compile_json(&read(
        repository().join("conformance/CF-SYS-HSL/ab-single/policy.json"),
    )));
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
    let policy = read(repository().join("spec/examples/policies/singapore-distance.json"));
    let error = match compile_json(&policy) {
        Ok(_) => panic!("distance policy unexpectedly compiled"),
        Err(error) => error,
    };
    let Some(issue) = error
        .issues()
        .iter()
        .find(|issue| issue.json_pointer() == "/price_schedules/0/base/kind")
    else {
        panic!("missing distance unsupported issue: {error:?}");
    };
    assert_eq!(issue.code(), "UNSUPPORTED_FEATURE");
    assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
    assert_eq!(issue.taxonomy_id(), Some("P-04"));
    let json = ok(error.to_json());
    assert!(json.contains("\"error\":\"policy_compile_failed\""));
    assert!(json.contains("\"json_pointer\":\"/price_schedules/0/base/kind\""));
}

#[test]
fn malformed_numeric_and_duplicate_inputs_fail_loudly() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let text = match String::from_utf8(fixture) {
        Ok(text) => text,
        Err(error) => panic!("fixture UTF-8 failed: {error}"),
    };
    let duplicate = text.replacen(
        "\"policy_id\": \"digest-fixture\",",
        "\"policy_id\": \"digest-fixture\",\n  \"policy_id\": \"duplicate\",",
        1,
    );
    let duplicate_error = match compile_json(duplicate.as_bytes()) {
        Ok(_) => panic!("duplicate object name unexpectedly compiled"),
        Err(error) => error,
    };
    assert_eq!(duplicate_error.issues()[0].code(), "INVALID_SOURCE");

    let floating = text.replacen("\"amount_minor\": 250", "\"amount_minor\": 2.5", 1);
    let float_error = match compile_json(floating.as_bytes()) {
        Ok(_) => panic!("floating price unexpectedly compiled"),
        Err(error) => error,
    };
    assert_eq!(float_error.issues()[0].code(), "INVALID_SOURCE");
}

#[test]
fn complete_policy_schema_is_enforced_before_profile_validation() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let original: serde_json::Value = ok(serde_json::from_slice(&fixture));
    let mutations = [
        ("/embedded_tests/0", {
            let mut value = original.clone();
            value["embedded_tests"][0] = serde_json::Value::Null;
            value
        }),
        ("/products/0/bogus", {
            let mut value = original.clone();
            value["products"][0]["bogus"] = serde_json::json!(1);
            value
        }),
        ("/products/0/kind", {
            let mut value = original;
            value["products"][0]["kind"] = serde_json::json!("bogus");
            value
        }),
    ];

    for (pointer, value) in mutations {
        let error = match compile_json(&ok(serde_json::to_vec(&value))) {
            Ok(_) => panic!("schema-invalid policy unexpectedly compiled at {pointer}"),
            Err(error) => error,
        };
        let Some(issue) = error
            .issues()
            .iter()
            .find(|issue| issue.json_pointer() == pointer)
        else {
            panic!("missing schema issue at {pointer}: {error:?}");
        };
        assert_eq!(issue.code(), "POLICY_SCHEMA_VIOLATION");
        assert_eq!(issue.kind(), IssueKind::InvalidPolicy);
        assert_eq!(issue.taxonomy_id(), None);
    }
}

#[test]
fn yaml_tags_and_non_string_mapping_keys_are_rejected_at_decode() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let text = ok(String::from_utf8(fixture));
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

    for (case, source) in [
        ("tagged scalar", tagged),
        ("non-string key", non_string_key),
    ] {
        let error = match compile_yaml(source.as_bytes()) {
            Ok(_) => panic!("{case} unexpectedly compiled"),
            Err(error) => error,
        };
        assert_eq!(error.issues().len(), 1);
        assert_eq!(error.issues()[0].code(), "INVALID_SOURCE");
        assert_eq!(error.issues()[0].kind(), IssueKind::InvalidPolicy);
    }
}

#[test]
fn every_unsupported_product_kind_reports_its_taxonomy() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let original: serde_json::Value = ok(serde_json::from_slice(&fixture));
    let cases = [
        ("supplement", "P-06", None),
        (
            "bundle",
            "P-18",
            Some(serde_json::json!({
                "balance_terms": {"kind": "ride_bundle", "initial_units": 10, "units_per_use": 1}
            })),
        ),
        (
            "stored_value",
            "P-18",
            Some(serde_json::json!({
                "balance_terms": {"kind": "stored_value", "initial_units": 10, "units_per_use": 1}
            })),
        ),
        (
            "group",
            "P-13",
            Some(serde_json::json!({
                "group_terms": {"minimum_slots": 1, "maximum_slots": 4, "pricing": "fixed_group"}
            })),
        ),
        (
            "penalty",
            "P-16",
            Some(serde_json::json!({
                "penalty_terms": {"reason": "inspection", "price_schedule_id": "flat-fare"}
            })),
        ),
        (
            "through_fare",
            "P-20",
            Some(serde_json::json!({"through_operator_ids": ["OPERATOR"]})),
        ),
    ];

    for (kind, taxonomy, extra) in cases {
        let mut value = original.clone();
        value["products"][0]["kind"] = serde_json::json!(kind);
        if let Some(extra) = extra {
            let object = value["products"][0]
                .as_object_mut()
                .unwrap_or_else(|| panic!("fixture product is not an object"));
            let extra = extra
                .as_object()
                .unwrap_or_else(|| panic!("test extra is not an object"));
            object.extend(extra.clone());
        }
        let error = match compile_json(&ok(serde_json::to_vec(&value))) {
            Ok(_) => panic!("unsupported product kind {kind} unexpectedly compiled"),
            Err(error) => error,
        };
        let issue = error
            .issues()
            .iter()
            .find(|issue| issue.json_pointer() == "/products/0/kind")
            .unwrap_or_else(|| panic!("missing product-kind issue for {kind}: {error:?}"));
        assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
        assert_eq!(issue.taxonomy_id(), Some(taxonomy));
    }
}

#[test]
fn unsupported_matcher_selectors_report_their_taxonomies() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let original: serde_json::Value = ok(serde_json::from_slice(&fixture));
    let cases = [
        ("operator_ids", serde_json::json!(["OP"]), "P-20"),
        ("network_ids", serde_json::json!(["NETWORK"]), "P-20"),
        ("route_ids", serde_json::json!(["ROUTE"]), "P-07"),
        ("service_classes", serde_json::json!(["EXPRESS"]), "P-07"),
        ("rider_category_ids", serde_json::json!(["ADULT"]), "P-12"),
        ("media_ids", serde_json::json!(["CARD"]), "P-14"),
        ("directions", serde_json::json!(["inbound"]), "P-09"),
    ];

    for (selector, selector_value, taxonomy) in cases {
        let mut value = original.clone();
        value["products"][0]["eligibility"][selector] = selector_value;
        let pointer = format!("/products/0/eligibility/{selector}");
        let error = match compile_json(&ok(serde_json::to_vec(&value))) {
            Ok(_) => panic!("unsupported matcher {selector} unexpectedly compiled"),
            Err(error) => error,
        };
        let issue = error
            .issues()
            .iter()
            .find(|issue| issue.json_pointer() == pointer)
            .unwrap_or_else(|| panic!("missing matcher issue for {selector}: {error:?}"));
        assert_eq!(issue.kind(), IssueKind::UnsupportedFeature);
        assert_eq!(issue.taxonomy_id(), Some(taxonomy));
    }
}

#[test]
fn cap_benefit_scope_product_references_are_validated() {
    let fixture = read(repository().join("conformance/CF-SYS-HSL/ab-single/policy.json"));
    let mut value: serde_json::Value = ok(serde_json::from_slice(&fixture));
    value["caps"][0]["eligibility"]["benefit_scope"] =
        serde_json::json!({"product_ids": ["MISSING"]});
    let error = match compile_json(&ok(serde_json::to_vec(&value))) {
        Ok(_) => panic!("unknown cap benefit product unexpectedly compiled"),
        Err(error) => error,
    };
    let issue = error
        .issues()
        .iter()
        .find(|issue| issue.json_pointer() == "/caps/0/eligibility/benefit_scope/product_ids/0")
        .unwrap_or_else(|| panic!("missing benefit-scope reference issue: {error:?}"));
    assert_eq!(issue.code(), "UNKNOWN_REFERENCE");
    assert_eq!(issue.kind(), IssueKind::InvalidPolicy);
    assert_eq!(issue.taxonomy_id(), Some("C-07"));
}

#[test]
fn certificate_overflow_fails_loudly() {
    let fixture = read(repository().join("conformance/CF-SYS-HSL/ab-single/policy.json"));
    let mut value: serde_json::Value = ok(serde_json::from_slice(&fixture));
    value["journey_rules"]["transfers"][0]["maximum_transfers"] = serde_json::json!(u32::MAX);
    let error = match compile_json(&ok(serde_json::to_vec(&value))) {
        Ok(_) => panic!("overflowing resource certificate unexpectedly compiled"),
        Err(error) => error,
    };
    assert_eq!(error.issues().len(), 1);
    assert_eq!(error.issues()[0].code(), "RESOURCE_CERTIFICATE_OVERFLOW");
    assert_eq!(error.issues()[0].kind(), IssueKind::InvalidPolicy);
    assert_eq!(error.issues()[0].taxonomy_id(), Some("G-03"));
}

#[test]
fn semantic_reference_and_currency_failures_keep_exact_pointers() {
    let fixture = read(repository().join("spec/fixtures/canonical-json/authored-policy.json"));
    let mut value: serde_json::Value = match serde_json::from_slice(&fixture) {
        Ok(value) => value,
        Err(error) => panic!("fixture parse failed: {error}"),
    };
    value["products"][0]["price_schedule_id"] = serde_json::json!("missing");
    value["price_schedules"][0]["base"]["price"]["currency"] = serde_json::json!("USD");
    let source = ok(serde_json::to_vec(&value));
    let error = match compile_json(&source) {
        Ok(_) => panic!("invalid references unexpectedly compiled"),
        Err(error) => error,
    };
    let pointers: Vec<&str> = error
        .issues()
        .iter()
        .map(policy_core::CompileIssue::json_pointer)
        .collect();
    assert!(pointers.contains(&"/price_schedules/0/base/price/currency"));
    assert!(pointers.contains(&"/products/0/price_schedule_id"));
}
