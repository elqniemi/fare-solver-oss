#!/usr/bin/env python3
"""Prove the frozen FFI error taxonomy agrees across public contracts."""

from __future__ import annotations

from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parent.parent
PROTO = ROOT / "spec" / "proto" / "fare_solver" / "v1" / "engine.proto"
HEADER = ROOT / "spec" / "include" / "fare_solver.h"
DOC = ROOT / "spec" / "ffi.md"

EXPECTED = {
    "UNSPECIFIED": 0,
    "INVALID_ARGUMENT": 1,
    "INVALID_PROTOBUF": 2,
    "UNSUPPORTED_ABI_VERSION": 3,
    "UNSUPPORTED_SCHEMA_VERSION": 4,
    "POLICY_INVALID": 5,
    "POLICY_DIGEST_MISMATCH": 6,
    "PRICE_EPOCH_MISSING": 7,
    "PRICE_EPOCH_INVALID": 8,
    "EVENT_INVALID": 9,
    "SNAPSHOT_INVALID": 10,
    "OUT_OF_PROFILE": 11,
    "FUEL_EXHAUSTED": 12,
    "MEMORY_LIMIT_EXCEEDED": 13,
    "ARITHMETIC_OVERFLOW": 14,
    "INTERNAL": 15,
}


def parse_contract(path: Path, pattern: str) -> dict[str, int]:
    """Extract error constant names and values with a contract-specific regex."""
    text = path.read_text(encoding="utf-8")
    return {name: int(value) for name, value in re.findall(pattern, text, re.MULTILINE)}


def main() -> int:
    """Compare all public representations to the frozen v1 mapping."""
    doc_text = DOC.read_text(encoding="utf-8")
    documented = {
        name: int(value)
        for value, name in re.findall(
            r"^\|\s*([0-9]+)\s*\|\s*`FARE_ERROR_CODE_([A-Z0-9_]+)`\s*\|",
            doc_text,
            re.MULTILINE,
        )
    }
    contracts = {
        "protobuf": parse_contract(
            PROTO, r"^\s*FARE_ERROR_CODE_([A-Z0-9_]+)\s*=\s*([0-9]+);"
        ),
        "C header": parse_contract(
            HEADER, r"^\s*FARE_ERROR_CODE_([A-Z0-9_]+)\s*=\s*([0-9]+),?"
        ),
        "FFI documentation": documented,
    }

    failures = [
        f"{label} error codes differ: expected {EXPECTED!r}, found {actual!r}"
        for label, actual in contracts.items()
        if actual != EXPECTED
    ]
    if failures:
        print("\n".join(failures), file=sys.stderr)
        return 1

    print(f"verified {len(EXPECTED)} frozen FFI error codes across protobuf, C, and docs")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
