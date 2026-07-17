#!/usr/bin/env python3
"""Validate canonical event fixtures against the Draft 2020-12 schema."""

from __future__ import annotations

import json
from pathlib import Path
import sys

from jsonschema import Draft202012Validator, FormatChecker


REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA_PATH = REPO_ROOT / "spec" / "fare-event.schema.json"
VALID_DIR = REPO_ROOT / "spec" / "examples" / "events" / "valid"
INVALID_DIR = REPO_ROOT / "spec" / "examples" / "events" / "invalid"


def load_json(path: Path) -> object:
    """Load one UTF-8 JSON document."""
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


def main() -> int:
    """Validate positive fixtures and prove negative fixtures are rejected."""
    schema = load_json(SCHEMA_PATH)
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema, format_checker=FormatChecker())

    valid_paths = sorted(VALID_DIR.glob("*.json"))
    invalid_paths = sorted(INVALID_DIR.glob("*.json"))
    failures: list[str] = []

    if len(valid_paths) < 12:
        failures.append(f"expected at least 12 valid examples, found {len(valid_paths)}")

    covered_types: set[str] = set()
    for path in valid_paths:
        instance = load_json(path)
        if isinstance(instance, dict) and isinstance(instance.get("event_type"), str):
            covered_types.add(instance["event_type"])
        errors = sorted(validator.iter_errors(instance), key=lambda error: list(error.path))
        for error in errors:
            location = "/".join(str(part) for part in error.absolute_path) or "<root>"
            failures.append(f"{path.relative_to(REPO_ROOT)}:{location}: {error.message}")

    expected_types = set(schema["properties"]["event_type"]["enum"])
    missing_types = sorted(expected_types - covered_types)
    if missing_types:
        failures.append(f"valid examples do not cover event types: {', '.join(missing_types)}")

    if not invalid_paths:
        failures.append("expected at least one invalid example")
    for path in invalid_paths:
        if validator.is_valid(load_json(path)):
            failures.append(f"{path.relative_to(REPO_ROOT)} unexpectedly validates")

    if failures:
        print("\n".join(failures), file=sys.stderr)
        return 1

    print(
        f"validated {len(valid_paths)} positive examples covering "
        f"{len(covered_types)} event types; rejected {len(invalid_paths)} negative examples"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
