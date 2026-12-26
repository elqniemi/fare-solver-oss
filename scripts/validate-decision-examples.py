#!/usr/bin/env python3
"""Validate Decision v1 examples and ledger/explanation completeness."""

from __future__ import annotations

from copy import deepcopy
from typing import Any

from jsonschema import Draft202012Validator

from fixture_checks import decision_semantic_errors, schema_validator, valid_examples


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


def assert_rejected(validator: Draft202012Validator, decision: dict[str, Any], label: str) -> None:
    """Require a schema mutation to be rejected."""
    if validator.is_valid(decision):
        raise SystemExit(f"negative schema mutation accepted: {label}")


def assert_semantically_rejected(decision: dict[str, Any], label: str) -> None:
    """Require a semantic mutation to be rejected."""
    if not decision_semantic_errors(decision):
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

    missing_child = deepcopy(canonical)
    missing_child["explanation"]["nodes"][0]["child_node_ids"].append("node_missing")
    assert_semantically_rejected(missing_child, "missing child")

    duplicate_node = deepcopy(canonical)
    duplicate_node["explanation"]["nodes"].append(
        deepcopy(duplicate_node["explanation"]["nodes"][0])
    )
    assert_semantically_rejected(duplicate_node, "duplicate node")

    branch = deepcopy(canonical)
    nodes = branch["explanation"]["nodes"]
    nodes.append({**nodes[0], "node_id": "node_extra", "child_node_ids": [], "ledger_entry_ids": []})
    assert_semantically_rejected(branch, "unreachable child")
    nodes[0]["child_node_ids"].append("node_extra")
    if decision_semantic_errors(branch):
        raise SystemExit("valid explanation branch rejected")
    nodes[-1]["child_node_ids"].append("node_extra")
    assert_semantically_rejected(branch, "explanation cycle")

    duplicate_ledger_reference = deepcopy(canonical)
    duplicate_ledger_reference["explanation"]["nodes"][0]["ledger_entry_ids"].append(
        "entry_01_debit"
    )
    assert_semantically_rejected(duplicate_ledger_reference, "duplicate ledger reference")


def main() -> None:
    validator = schema_validator("decision.schema.json")
    examples = valid_examples(validator, "decisions", minimum=1)
    observed_types: set[str] = set()
    for path, decision in examples.items():
        violations = decision_semantic_errors(decision)
        if violations:
            raise SystemExit(f"{path}: {'; '.join(violations)}")
        observed_types.update(entry["type"] for entry in decision["ledger_delta"])

    if observed_types != LEDGER_TYPES:
        missing = ", ".join(sorted(LEDGER_TYPES - observed_types))
        extra = ", ".join(sorted(observed_types - LEDGER_TYPES))
        raise SystemExit(f"ledger type coverage mismatch; missing=[{missing}] extra=[{extra}]")
    run_negative_mutations(validator, decision)
    print(f"decision schema: {len(examples)} valid examples, 8 negative mutations rejected")


if __name__ == "__main__":
    main()

