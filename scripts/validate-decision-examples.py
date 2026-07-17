#!/usr/bin/env python3
"""Validate Decision v1 examples and ledger/explanation completeness."""

from __future__ import annotations

import json
from pathlib import Path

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


def main() -> None:
    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema, format_checker=FormatChecker())
    examples = sorted(EXAMPLE_DIRECTORY.glob("*.json"))
    if not examples:
        raise SystemExit("no decision examples found")

    observed_types: set[str] = set()
    for path in examples:
        decision = json.loads(path.read_text(encoding="utf-8"))
        errors = sorted(validator.iter_errors(decision), key=lambda error: list(error.path))
        if errors:
            rendered = "\n".join(
                f"{path}:{'/'.join(map(str, error.path))}: {error.message}"
                for error in errors
            )
            raise SystemExit(rendered)
        ledger = decision["ledger_delta"]
        observed_types.update(entry["type"] for entry in ledger)
        ledger_ids = {entry["entry_id"] for entry in ledger}
        explained_ids = {
            entry_id
            for node in decision["explanation"]["nodes"]
            for entry_id in node["ledger_entry_ids"]
        }
        if ledger_ids != explained_ids:
            raise SystemExit(f"{path}: explanation must reference every ledger entry exactly")
        for entry in ledger:
            if not entry["rule_ids"] or not entry["event_ids"]:
                raise SystemExit(f"{path}: {entry['entry_id']} lacks rule or event evidence")

    if observed_types != LEDGER_TYPES:
        missing = ", ".join(sorted(LEDGER_TYPES - observed_types))
        extra = ", ".join(sorted(observed_types - LEDGER_TYPES))
        raise SystemExit(f"ledger type coverage mismatch; missing=[{missing}] extra=[{extra}]")


if __name__ == "__main__":
    main()

