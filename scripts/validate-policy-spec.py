#!/usr/bin/env python3
"""Validate the SPEC-02 schema and its positive and negative fixtures."""

from __future__ import annotations

import json
import sys
from pathlib import Path

try:
    from jsonschema import Draft202012Validator, FormatChecker
except ImportError:
    print("install the test dependency with: python -m pip install jsonschema", file=sys.stderr)
    raise


ROOT = Path(__file__).resolve().parents[1]
SCHEMA_PATH = ROOT / "spec" / "policy.schema.json"
VALID_DIR = ROOT / "spec" / "examples" / "policies"
INVALID_DIR = ROOT / "spec" / "examples" / "policies-invalid"


def main() -> int:
    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema, format_checker=FormatChecker())
    failures: list[str] = []

    valid_fixtures = sorted(VALID_DIR.glob("*.json"))
    invalid_fixtures = sorted(INVALID_DIR.glob("*.json"))
    if len(valid_fixtures) < 10:
        failures.append(f"expected at least 10 valid archetypes, found {len(valid_fixtures)}")
    if len(invalid_fixtures) < 4:
        failures.append(f"expected at least 4 invalid fixtures, found {len(invalid_fixtures)}")

    for path in valid_fixtures:
        instance = json.loads(path.read_text(encoding="utf-8"))
        errors = sorted(validator.iter_errors(instance), key=lambda error: list(error.absolute_path))
        for error in errors:
            location = "/" + "/".join(str(part) for part in error.absolute_path)
            failures.append(f"{path.relative_to(ROOT)}{location}: {error.message}")

    for path in invalid_fixtures:
        instance = json.loads(path.read_text(encoding="utf-8"))
        if validator.is_valid(instance):
            failures.append(f"{path.relative_to(ROOT)} unexpectedly validated")

    if failures:
        for failure in failures:
            print(f"policy schema error: {failure}", file=sys.stderr)
        return 1

    print(f"policy schema: {len(valid_fixtures)} valid and {len(invalid_fixtures)} invalid fixtures checked")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

