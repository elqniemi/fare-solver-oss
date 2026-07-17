#!/usr/bin/env python3
"""Validate Decision v1 examples and ledger/explanation completeness."""

from __future__ import annotations

from collections import Counter
from copy import deepcopy
from datetime import datetime
import json
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator, FormatChecker


ROOT = Path(__file__).resolve().parent.parent
SCHEMA_PATH = ROOT / "spec" / "decision.schema.json"
EXAMPLE_DIRECTORY = ROOT / "spec" / "examples" / "decisions"
LEDGER_TYPES = {
    "debit",
    "credit",
    "entitlement_grant",
    "entitlement_expiry",
    "cap_progress",
    "cap_reached",
    "product_replacement",
    "incomplete_journey",
    "manual_adjustment",
    "clearing_allocation",
    "period_finalization",
    "period_revision",
    "tier_discount",
    "deductible_progress",
}


def semantic_errors(decision: dict[str, Any]) -> list[str]:
    """Return cross-reference and append-only semantic violations."""
    errors: list[str] = []
    ledger = decision["ledger_delta"]
    ledger_ids = [entry["entry_id"] for entry in ledger]
    if len(ledger_ids) != len(set(ledger_ids)):
        errors.append("ledger entry IDs must be unique")

    effective_times = [datetime.fromisoformat(entry["effective_at"]) for entry in ledger]
    if effective_times != sorted(effective_times):
        errors.append("ledger entries must be in causal effective-time order")

    entry_types = {entry["type"] for entry in ledger}
    finality = decision["finality"]
    if "period_revision" in entry_types and finality != "revised":
        errors.append("a period revision requires revised finality")
    if "period_finalization" in entry_types and finality == "provisional":
        errors.append("a provisional decision cannot finalize a period")

    graph = decision["explanation"]
    nodes = graph["nodes"]
    node_ids = [node["node_id"] for node in nodes]
    if len(node_ids) != len(set(node_ids)):
        errors.append("explanation node IDs must be unique")
        return errors
    by_id = {node["node_id"]: node for node in nodes}
    root = graph["root_node_id"]
    if root not in by_id:
        errors.append("explanation root must reference an existing node")
        return errors

    for node in nodes:
        missing = set(node["child_node_ids"]) - set(by_id)
        if missing:
            errors.append(f"{node['node_id']} references missing children: {sorted(missing)}")

    visiting: set[str] = set()
    visited: set[str] = set()

    def walk(node_id: str) -> None:
        if node_id in visiting:
            errors.append("explanation graph must be acyclic")
            return
        if node_id in visited or node_id not in by_id:
            return
        visiting.add(node_id)
        for child_id in by_id[node_id]["child_node_ids"]:
            walk(child_id)
        visiting.remove(node_id)
        visited.add(node_id)

    walk(root)
    unreachable = set(by_id) - visited
    if unreachable:
        errors.append(f"explanation nodes must be root-reachable: {sorted(unreachable)}")

    reference_counts = Counter(
        entry_id for node in nodes for entry_id in node["ledger_entry_ids"]
    )
    expected_ids = set(ledger_ids)
    if set(reference_counts) != expected_ids:
        errors.append("explanation must reference every and only emitted ledger entry")
    duplicated = sorted(entry_id for entry_id, count in reference_counts.items() if count != 1)
    if duplicated:
        errors.append(f"ledger entries must be explained exactly once: {duplicated}")

    for entry in ledger:
        if not entry["rule_ids"] or not entry["event_ids"]:
            errors.append(f"{entry['entry_id']} lacks rule or event evidence")
    return errors


def assert_rejected(validator: Draft202012Validator, decision: dict[str, Any], label: str) -> None:
    """Require a schema mutation to be rejected."""
    if not list(validator.iter_errors(decision)):
        raise SystemExit(f"negative schema mutation accepted: {label}")


def assert_semantically_rejected(decision: dict[str, Any], label: str) -> None:
    """Require a semantic mutation to be rejected."""
    if not semantic_errors(decision):
        raise SystemExit(f"negative semantic mutation accepted: {label}")


def run_negative_mutations(
    validator: Draft202012Validator, canonical: dict[str, Any]
) -> None:
    """Prove the schema and graph validator reject critical near-valid mutations."""
    negative_debit = deepcopy(canonical)
    negative_debit["ledger_delta"][0]["amount"]["minor_units"] = -1
    assert_rejected(validator, negative_debit, "negative debit")

    negative_settlement = deepcopy(canonical)
    negative_settlement["settlement_instruction"]["amount"]["minor_units"] = -1
    assert_rejected(validator, negative_settlement, "negative settlement")

    missing_root = deepcopy(canonical)
    missing_root["explanation"]["root_node_id"] = "node_missing"
    assert_semantically_rejected(missing_root, "missing root")

    duplicate_node = deepcopy(canonical)
    duplicate_node["explanation"]["nodes"].append(
        deepcopy(duplicate_node["explanation"]["nodes"][0])
    )
    assert_semantically_rejected(duplicate_node, "duplicate node")

    cycle = deepcopy(canonical)
    cycle["explanation"]["nodes"][0]["child_node_ids"] = ["node_root"]
    assert_semantically_rejected(cycle, "explanation cycle")

    duplicate_ledger_reference = deepcopy(canonical)
    duplicate_ledger_reference["explanation"]["nodes"][0]["ledger_entry_ids"].append(
        "entry_01_debit"
    )
    assert_semantically_rejected(duplicate_ledger_reference, "duplicate ledger reference")


def main() -> None:
    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema, format_checker=FormatChecker())
    examples = sorted(EXAMPLE_DIRECTORY.glob("*.json"))
    if not examples:
        raise SystemExit("no decision examples found")

    observed_types: set[str] = set()
    canonical: dict[str, Any] | None = None
    for path in examples:
        decision = json.loads(path.read_text(encoding="utf-8"))
        errors = sorted(validator.iter_errors(decision), key=lambda error: list(error.path))
        if errors:
            rendered = "\n".join(
                f"{path}:{'/'.join(map(str, error.path))}: {error.message}"
                for error in errors
            )
            raise SystemExit(rendered)
        violations = semantic_errors(decision)
        if violations:
            raise SystemExit(f"{path}: {'; '.join(violations)}")
        observed_types.update(entry["type"] for entry in decision["ledger_delta"])
        canonical = decision

    if observed_types != LEDGER_TYPES:
        missing = ", ".join(sorted(LEDGER_TYPES - observed_types))
        extra = ", ".join(sorted(observed_types - LEDGER_TYPES))
        raise SystemExit(f"ledger type coverage mismatch; missing=[{missing}] extra=[{extra}]")
    if canonical is None:
        raise SystemExit("no canonical decision example available")
    run_negative_mutations(validator, canonical)
    print(f"decision schema: {len(examples)} valid example; 6 negative mutations rejected")


if __name__ == "__main__":
    main()

