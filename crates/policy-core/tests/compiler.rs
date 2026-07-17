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
