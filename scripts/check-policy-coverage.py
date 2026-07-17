#!/usr/bin/env python3
"""Check SPEC-02 taxonomy coverage and monetary-schema invariants."""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[1]
SCHEMA_PATH = ROOT / "spec" / "policy.schema.json"
COVERAGE_PATH = ROOT / "spec" / "policy-coverage.md"
ROW = re.compile(r"^\| (P|W|C|J)-(\d{2}) \| `([^`]+)` \|")


def expected_ids() -> set[str]:
    return {
        *(f"P-{number:02d}" for number in range(1, 22)),
        *(f"W-{number:02d}" for number in range(1, 13)),
        *(f"C-{number:02d}" for number in range(1, 11)),
        *(f"J-{number:02d}" for number in range(2, 8)),
    }


def resolve_pointer(document: Any, pointer: str) -> Any:
    if not pointer.startswith("/"):
        raise ValueError("JSON pointer must begin with '/'")
    value = document
    for raw_token in pointer[1:].split("/"):
        token = raw_token.replace("~1", "/").replace("~0", "~")
        if isinstance(value, list):
            value = value[int(token)]
        else:
            value = value[token]
    return value


def find_defaults(value: Any, pointer: str = "") -> list[str]:
    defaults: list[str] = []
    if isinstance(value, dict):
        for key, child in value.items():
            child_pointer = f"{pointer}/{key.replace('~', '~0').replace('/', '~1')}"
            if key == "default":
                defaults.append(child_pointer)
            defaults.extend(find_defaults(child, child_pointer))
    elif isinstance(value, list):
        for index, child in enumerate(value):
            defaults.extend(find_defaults(child, f"{pointer}/{index}"))
    return defaults


def main() -> int:
    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    rows: dict[str, str] = {}
    duplicates: list[str] = []
    for line in COVERAGE_PATH.read_text(encoding="utf-8").splitlines():
        match = ROW.match(line)
        if not match:
            continue
        taxonomy_id = f"{match.group(1)}-{match.group(2)}"
        if taxonomy_id in rows:
            duplicates.append(taxonomy_id)
        rows[taxonomy_id] = match.group(3)

    errors: list[str] = []
    expected = expected_ids()
    if duplicates:
        errors.append(f"duplicate coverage rows: {', '.join(sorted(duplicates))}")
    missing = expected - rows.keys()
    extra = rows.keys() - expected
    if missing:
        errors.append(f"unmapped taxonomy IDs: {', '.join(sorted(missing))}")
    if extra:
        errors.append(f"unexpected taxonomy IDs: {', '.join(sorted(extra))}")

    for taxonomy_id, pointer in sorted(rows.items()):
        try:
            resolve_pointer(schema, pointer)
        except (KeyError, IndexError, TypeError, ValueError) as error:
            errors.append(f"{taxonomy_id}: invalid pointer {pointer!r}: {error}")

    defaults = find_defaults(schema)
    if defaults:
        errors.append("schema defaults are forbidden: " + ", ".join(defaults))

    if errors:
        for error in errors:
            print(f"policy coverage error: {error}", file=sys.stderr)
        return 1

    print(f"policy coverage: {len(rows)} taxonomy IDs mapped; no defaults")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

