#!/usr/bin/env python3
"""Validate v1 conformance layout, schemas, semantics, and hand-authored bytes."""

from __future__ import annotations

from collections import Counter
from datetime import datetime
import hashlib
import json
import re
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator, FormatChecker

from canonical_json import digest, load


ROOT = Path(__file__).resolve().parents[1]
CORPUS = ROOT / "conformance"
EXPECTED_FILES = {
    "case.json",
    "policy.json",
    "events.json",
    "compiled-ir.bin",
    "expected-decision.json",
}
FAMILY_PATTERN = re.compile(r"^CF-[A-Z0-9-]+$")
CASE_PATTERN = re.compile(r"^[a-z0-9][a-z0-9-]*$")
TAXONOMY_PATTERN = re.compile(r"^(?:P|W|C|J|G)-[0-9]{2}$")
DIGEST_PATTERN = re.compile(r"^sha256:[0-9a-f]{64}$")
M1_FAMILIES = (
    "CF-C05",
    "CF-EDGE-DST",
    "CF-EDGE-REPLAY",
    "CF-EDGE-TIEBREAK",
    "CF-J03",
    "CF-P01",
    "CF-P02",
    "CF-SYS-HSL",
    "CF-W01",
)
NON_FARE_CORPORA = frozenset({"agent"})


def fare_family_directory_error(name: str) -> str | None:
    """Classify one top-level conformance directory without hiding unknown trees."""
    if name in NON_FARE_CORPORA or FAMILY_PATTERN.fullmatch(name):
        return None
    return f"invalid family directory: {name}"


def prove_corpus_directory_guards() -> None:
    """Keep the colocated FAIP corpus allowed while unknown directories fail loudly."""
    assert fare_family_directory_error("CF-SYS-HSL") is None
    assert fare_family_directory_error("agent") is None
    assert fare_family_directory_error("misc") == "invalid family directory: misc"


def decision_semantic_errors(decision: dict[str, Any]) -> list[str]:
    """Check append-only ledger and explanation graph invariants."""
    errors: list[str] = []
    ledger = decision["ledger_delta"]
    ledger_ids = [entry["entry_id"] for entry in ledger]
    if len(ledger_ids) != len(set(ledger_ids)):
        errors.append("ledger entry IDs must be unique")
    effective_times = [datetime.fromisoformat(entry["effective_at"]) for entry in ledger]
    if effective_times != sorted(effective_times):
        errors.append("ledger entries must be in causal effective-time order")
    entry_types = {entry["type"] for entry in ledger}
    if "period_revision" in entry_types and decision["finality"] != "revised":
        errors.append("a period revision requires revised finality")
    if "period_finalization" in entry_types and decision["finality"] == "provisional":
        errors.append("a provisional decision cannot finalize a period")

    nodes = decision["explanation"]["nodes"]
    node_ids = [node["node_id"] for node in nodes]
    if len(node_ids) != len(set(node_ids)):
        errors.append("explanation node IDs must be unique")
        return errors
    by_id = {node["node_id"]: node for node in nodes}
    root = decision["explanation"]["root_node_id"]
    if root not in by_id:
        errors.append("explanation root must exist")
        return errors
    if any(set(node["child_node_ids"]) - set(by_id) for node in nodes):
        errors.append("explanation child references must exist")
        return errors

    visiting: set[str] = set()
    visited: set[str] = set()

    def walk(node_id: str) -> None:
        if node_id in visiting:
            errors.append("explanation graph must be acyclic")
            return
        if node_id in visited:
            return
        visiting.add(node_id)
        for child_id in by_id[node_id]["child_node_ids"]:
            walk(child_id)
        visiting.remove(node_id)
        visited.add(node_id)

    walk(root)
    if set(by_id) != visited:
        errors.append("every explanation node must be root-reachable")
    references = Counter(
        entry_id for node in nodes for entry_id in node["ledger_entry_ids"]
    )
    if set(references) != set(ledger_ids) or any(count != 1 for count in references.values()):
        errors.append("every ledger entry must be explained exactly once")
    if any(not entry["rule_ids"] or not entry["event_ids"] for entry in ledger):
        errors.append("every ledger entry requires rule and event evidence")
    return errors


def schema_validator(name: str) -> Draft202012Validator:
    schema = json.loads((ROOT / "spec" / name).read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema, format_checker=FormatChecker())


def schema_errors(
    validator: Draft202012Validator, value: Any, label: str
) -> list[str]:
    return [
        f"{label}/{'/'.join(map(str, error.absolute_path))}: {error.message}"
        for error in sorted(
            validator.iter_errors(value), key=lambda error: list(error.absolute_path)
        )
    ]


def event_order_key(event: dict[str, Any]) -> tuple[datetime, str, int, str]:
    """Return deterministic keys that do not depend on compiled policy priority.

    M1 fixtures never place different event types at the same occurrence instant. The
    policy-priority position is therefore irrelevant and every remaining normative key is
    independently checkable.
    """
    return (
        datetime.fromisoformat(event["occurred_at"]),
        event["source"]["source_id"],
        event["source"]["source_sequence"],
        event["event_id"],
    )


def event_order_errors(events: list[dict[str, Any]]) -> list[str]:
    """Check accepted-event uniqueness and canonical ordering."""
    errors: list[str] = []
    event_ids = [event["event_id"] for event in events]
    if len(event_ids) != len(set(event_ids)):
        errors.append("accepted events must have unique event IDs")
    source_positions = [
        (
            event["account_ref"],
            event["source"]["source_id"],
            event["source"]["source_sequence"],
        )
        for event in events
    ]
    if len(source_positions) != len(set(source_positions)):
        errors.append("accepted events must have unique account/source/sequence positions")

    by_instant: dict[datetime, set[str]] = {}
    for event in events:
        by_instant.setdefault(datetime.fromisoformat(event["occurred_at"]), set()).add(
            event["event_type"]
        )
    if any(len(types) > 1 for types in by_instant.values()):
        errors.append(
            "fixtures with simultaneous different event types require compiled policy priority"
        )
    elif events != sorted(events, key=event_order_key):
        errors.append("events must be in canonical occurrence/source/sequence/ID order")
    return errors


def submission_order_errors(
    events: list[dict[str, Any]], submission_order: Any
) -> list[str]:
    """Check that ingestion order resolves exactly to the canonical accepted set."""
    if not isinstance(submission_order, list) or not submission_order:
        return ["submission_order must be a nonempty event-ID array"]
    if not all(isinstance(event_id, str) for event_id in submission_order):
        return ["submission_order must contain only event IDs"]
    accepted_ids = {event["event_id"] for event in events}
    submitted_ids = set(submission_order)
    errors: list[str] = []
    unknown = submitted_ids - accepted_ids
    missing = accepted_ids - submitted_ids
    if unknown:
        errors.append(f"submission_order names unknown events: {sorted(unknown)}")
    if missing:
        errors.append(f"submission_order omits accepted events: {sorted(missing)}")
    return errors


def replay_case_errors(
    case: str, events: list[dict[str, Any]], manifest: dict[str, Any]
) -> list[str]:
    """Require replay edge cases to encode the ingestion behavior they claim."""
    if case not in {"late-event-canonical-order", "identical-duplicate-dedup"}:
        return []
    submission_order = manifest.get("submission_order")
    if not isinstance(submission_order, list):
        return [f"{case} requires an explicit submission_order"]
    if case == "late-event-canonical-order":
        canonical_order = [event["event_id"] for event in events]
        if submission_order == canonical_order:
            return ["late-event-canonical-order must ingest events out of canonical order"]
    elif len(submission_order) == len(set(submission_order)):
        return ["identical-duplicate-dedup must submit an event ID more than once"]
    return []


def tie_break_case_errors(
    case: str, policy: dict[str, Any], decision: dict[str, Any]
) -> list[str]:
    """Protect the authored inputs that isolate M1 objective components."""
    if case not in {"equal-cost-product-id", "adversarial-product-priority"}:
        return []
    products = {product["id"]: product for product in policy["products"]}
    required = {"A_SINGLE", "B_SINGLE"}
    if not required <= set(products):
        return [f"{case} requires authored A_SINGLE and B_SINGLE candidates"]
    first = products["A_SINGLE"]
    second = products["B_SINGLE"]
    errors: list[str] = []
    for field in ("kind", "price_schedule_id", "charging_basis", "eligibility"):
        if first[field] != second[field]:
            errors.append(f"{case} candidates differ before the claimed objective at {field}")
    if case == "equal-cost-product-id":
        if first["priority"] != second["priority"]:
            errors.append("equal-cost-product-id candidates must have equal product priority")
    elif not first["priority"] < second["priority"]:
        errors.append(
            "adversarial-product-priority requires A_SINGLE priority before B_SINGLE"
        )
    selected = decision["ledger_delta"][0]["details"].get("product_ref")
    if selected != "A_SINGLE":
        errors.append(f"{case} must select A_SINGLE")
    if case == "adversarial-product-priority":
        authored_evidence_ids = set(products) | {
            schedule["id"] for schedule in policy["price_schedules"]
        }
        decision_rule_ids = {
            rule_id
            for entry in decision["ledger_delta"]
            for rule_id in entry["rule_ids"]
        }
        if not decision_rule_ids or not decision_rule_ids <= authored_evidence_ids:
            errors.append(
                "adversarial-product-priority evidence must reference authored semantic IDs"
            )
    return errors


def prove_event_order_guards() -> None:
    """Prove the validator rejects ordering and accepted-identity mutations."""
    first = {
        "event_id": "evt_a",
        "account_ref": "acct_test",
        "event_type": "validate",
        "occurred_at": "2026-01-01T08:00:00Z",
        "source": {"source_id": "source_test", "source_sequence": 1},
    }
    second = {
        "event_id": "evt_b",
        "account_ref": "acct_test",
        "event_type": "validate",
        "occurred_at": "2026-01-01T09:00:00Z",
        "source": {"source_id": "source_test", "source_sequence": 2},
    }
    if event_order_errors([first, second]):
        raise AssertionError("event ordering guard rejected its ordered control")
    if "events must be in canonical occurrence/source/sequence/ID order" not in event_order_errors(
        [second, first]
    ):
        raise AssertionError("event ordering guard accepted a reversed fixture")
    if "accepted events must have unique event IDs" not in event_order_errors([first, first]):
        raise AssertionError("event identity guard accepted a duplicate")
    if submission_order_errors([first, second], [second["event_id"], first["event_id"]]):
        raise AssertionError("submission-order guard rejected late ingestion")
    if submission_order_errors([first], [first["event_id"], first["event_id"]]):
        raise AssertionError("submission-order guard rejected an idempotent duplicate")
    if not submission_order_errors([first, second], [first["event_id"]]):
        raise AssertionError("submission-order guard accepted an omitted event")
    if not submission_order_errors([first], ["evt_unknown"]):
        raise AssertionError("submission-order guard accepted an unknown event")
    late_manifest = {"submission_order": [second["event_id"], first["event_id"]]}
    if replay_case_errors("late-event-canonical-order", [first, second], late_manifest):
        raise AssertionError("late replay guard rejected out-of-order ingestion")
    if not replay_case_errors("late-event-canonical-order", [first, second], {}):
        raise AssertionError("late replay guard accepted an implicit canonical submission")
    duplicate_manifest = {"submission_order": [first["event_id"], first["event_id"]]}
    if replay_case_errors("identical-duplicate-dedup", [first], duplicate_manifest):
        raise AssertionError("duplicate replay guard rejected an identical retry")
    if not replay_case_errors(
        "identical-duplicate-dedup", [first], {"submission_order": [first["event_id"]]}
    ):
        raise AssertionError("duplicate replay guard accepted a single submission")


def prove_tie_break_guards() -> None:
    """Prove objective-isolation guards reject the reviewed fixture mutations."""
    policy = {
        "price_schedules": [{"id": "base-price"}],
        "products": [
            {
                "id": "A_SINGLE",
                "kind": "single",
                "price_schedule_id": "base-price",
                "charging_basis": "boarding",
                "priority": 10,
                "eligibility": {"mode_ids": ["bus"]},
            },
            {
                "id": "B_SINGLE",
                "kind": "single",
                "price_schedule_id": "base-price",
                "charging_basis": "boarding",
                "priority": 10,
                "eligibility": {"mode_ids": ["bus"]},
            },
        ],
    }
    decision = {
        "ledger_delta": [
            {"details": {"product_ref": "A_SINGLE"}, "rule_ids": ["A_SINGLE"]}
        ]
    }
    if tie_break_case_errors("equal-cost-product-id", policy, decision):
        raise AssertionError("product-ID guard rejected its equal-priority control")
    policy["products"][1]["priority"] = 20
    if not tie_break_case_errors("equal-cost-product-id", policy, decision):
        raise AssertionError("product-ID guard accepted unequal priorities")
    if tie_break_case_errors("adversarial-product-priority", policy, decision):
        raise AssertionError("product-priority guard rejected its authored control")
    decision["ledger_delta"][0]["rule_ids"] = ["UNAUTHORED_RULE"]
    if not tie_break_case_errors("adversarial-product-priority", policy, decision):
        raise AssertionError("product-priority guard accepted unauthored rule evidence")


def validate_case(
    family_directory: Path,
    case_directory: Path,
    policy_validator: Draft202012Validator,
    event_validator: Draft202012Validator,
    decision_validator: Draft202012Validator,
) -> list[str]:
    errors: list[str] = []
    family = family_directory.name
    case = case_directory.name
    label = f"{family}/{case}"
    actual_files = {path.name for path in case_directory.iterdir() if path.is_file()}
    if actual_files != EXPECTED_FILES:
        errors.append(
            f"{label}: files differ; missing={sorted(EXPECTED_FILES - actual_files)}, "
            f"extra={sorted(actual_files - EXPECTED_FILES)}"
        )
        return errors
    if any(path.is_symlink() for path in case_directory.iterdir()):
        errors.append(f"{label}: symlinks are forbidden")

    manifest = load(case_directory / "case.json")
    required_manifest = {
        "format_version",
        "family",
        "case",
        "taxonomy_ids",
        "description",
        "evaluation_at",
        "expected_decision_digest",
    }
    optional_manifest = {"submission_order"}
    if (
        not isinstance(manifest, dict)
        or not required_manifest <= set(manifest)
        or not set(manifest) <= required_manifest | optional_manifest
    ):
        errors.append(f"{label}: case.json must have the closed v1 field set")
        return errors
    if manifest["format_version"] != "1":
        errors.append(f"{label}: unsupported format_version")
    if manifest["family"] != family or manifest["case"] != case:
        errors.append(f"{label}: manifest identity differs from directories")
    taxonomy_ids = manifest["taxonomy_ids"]
    if (
        not isinstance(taxonomy_ids, list)
        or not taxonomy_ids
        or taxonomy_ids != sorted(set(taxonomy_ids))
        or not all(
            isinstance(item, str) and TAXONOMY_PATTERN.fullmatch(item)
            for item in taxonomy_ids
        )
    ):
        errors.append(f"{label}: taxonomy_ids must be nonempty, unique, sorted IDs")
    if not isinstance(manifest["description"], str) or not manifest["description"]:
        errors.append(f"{label}: description must be nonempty")
    try:
        evaluation_at = datetime.fromisoformat(manifest["evaluation_at"])
        if evaluation_at.utcoffset() is None:
            errors.append(f"{label}: evaluation_at requires a UTC offset")
    except (TypeError, ValueError):
        errors.append(f"{label}: evaluation_at is not RFC 3339")
    if not isinstance(manifest["expected_decision_digest"], str) or not DIGEST_PATTERN.fullmatch(
        manifest["expected_decision_digest"]
    ):
        errors.append(f"{label}: malformed expected_decision_digest")

    derivation = (family_directory / "DERIVATION.md").read_text(encoding="utf-8")
    if f"## `{case}`" not in derivation:
        errors.append(f"{label}: DERIVATION.md has no case section")

    policy = load(case_directory / "policy.json")
    events = load(case_directory / "events.json")
    decision = load(case_directory / "expected-decision.json")
    errors.extend(schema_errors(policy_validator, policy, f"{label}/policy.json"))
    if not isinstance(events, list):
        errors.append(f"{label}: events.json must be an array")
        events = []
    for index, event in enumerate(events):
        errors.extend(schema_errors(event_validator, event, f"{label}/events.json/{index}"))
    errors.extend(
        schema_errors(decision_validator, decision, f"{label}/expected-decision.json")
    )
    if errors:
        return errors

    errors.extend(f"{label}: {error}" for error in event_order_errors(events))
    submission_order = manifest.get(
        "submission_order", [event["event_id"] for event in events]
    )
    errors.extend(
        f"{label}: {error}"
        for error in submission_order_errors(events, submission_order)
    )
    errors.extend(
        f"{label}: {error}" for error in replay_case_errors(case, events, manifest)
    )
    errors.extend(
        f"{label}: {error}" for error in tie_break_case_errors(case, policy, decision)
    )

    accounts = {event["account_ref"] for event in events}
    if len(accounts) > 1:
        errors.append(f"{label}: all events must belong to one account")
    event_ids = {event["event_id"] for event in events}
    referenced_event_ids = {
        event_id
        for entry in decision["ledger_delta"]
        for event_id in entry["event_ids"]
    }
    if not referenced_event_ids <= event_ids:
        errors.append(f"{label}: Decision references events outside events.json")

    policy_digest = digest(policy)
    if decision["authored_policy_digest"] != policy_digest:
        errors.append(f"{label}: authored_policy_digest differs from policy.json")
    ir_digest = "sha256:" + hashlib.sha256(
        (case_directory / "compiled-ir.bin").read_bytes()
    ).hexdigest()
    if decision["compiled_ir_digest"] != ir_digest:
        errors.append(f"{label}: compiled_ir_digest differs from compiled-ir.bin")
    expected_digest = digest(decision)
    if manifest["expected_decision_digest"] != expected_digest:
        errors.append(f"{label}: expected Decision digest mismatch")
    errors.extend(f"{label}: {error}" for error in decision_semantic_errors(decision))
    return errors


def main() -> None:
    prove_corpus_directory_guards()
    prove_event_order_guards()
    prove_tie_break_guards()
    policy_validator = schema_validator("policy.schema.json")
    event_validator = schema_validator("fare-event.schema.json")
    decision_validator = schema_validator("decision.schema.json")
    errors: list[str] = []
    case_count = 0
    cases_by_family: dict[str, list[str]] = {}
    family_directories = sorted(path for path in CORPUS.iterdir() if path.is_dir())
    for family_directory in family_directories:
        if family_directory.name in NON_FARE_CORPORA:
            # FAIP protocol fixtures have their own validator. They deliberately live beside
            # fare-vector families so a release can carry one versioned conformance corpus.
            continue
        directory_error = fare_family_directory_error(family_directory.name)
        if directory_error is not None:
            errors.append(directory_error)
            continue
        derivation = family_directory / "DERIVATION.md"
        if not derivation.is_file() or not derivation.read_text(encoding="utf-8").strip():
            errors.append(f"{family_directory.name}: missing or empty DERIVATION.md")
            continue
        case_directories = sorted(
            path for path in family_directory.iterdir() if path.is_dir()
        )
        cases_by_family[family_directory.name] = [path.name for path in case_directories]
        if not case_directories:
            errors.append(f"{family_directory.name}: no cases")
        for case_directory in case_directories:
            case_count += 1
            if not CASE_PATTERN.fullmatch(case_directory.name):
                errors.append(
                    f"{family_directory.name}: invalid case directory {case_directory.name}"
                )
                continue
            errors.extend(
                validate_case(
                    family_directory,
                    case_directory,
                    policy_validator,
                    event_validator,
                    decision_validator,
                )
            )
    for family in M1_FAMILIES:
        cases = cases_by_family.get(family, [])
        if len(cases) < 3:
            errors.append(f"{family}: expected at least 3 M1 cases, found {len(cases)}")
        if not any(case.startswith("adversarial-") for case in cases):
            errors.append(f"{family}: expected an adversarial-* M1 case")
    if case_count < 2:
        errors.append(f"expected at least two conformance cases, found {case_count}")
    if errors:
        raise SystemExit("\n".join(errors))
    print(f"conformance vectors: {case_count} hand-authored cases validated")


if __name__ == "__main__":
    main()
