#!/usr/bin/env python3
"""Require every instrumented branch in the money crate to be covered."""

from __future__ import annotations

import json
import pathlib
import sys
from typing import Any


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: check-money-rounding-coverage.py COVERAGE_JSON", file=sys.stderr)
        return 2

    report_path = pathlib.Path(sys.argv[1])
    report: dict[str, Any] = json.loads(report_path.read_text(encoding="utf-8"))
    matching_files = [
        file
        for data in report.get("data", [])
        for file in data.get("files", [])
        if pathlib.PurePath(file.get("filename", "")).as_posix().endswith(
            "/crates/money/src/lib.rs"
        )
    ]
    if not matching_files:
        print("money coverage data is missing", file=sys.stderr)
        return 1

    branch_count = sum(file["summary"]["branches"]["count"] for file in matching_files)
    covered_count = sum(file["summary"]["branches"]["covered"] for file in matching_files)
    if branch_count == 0:
        print("money coverage data contains no branches", file=sys.stderr)
        return 1
    if covered_count != branch_count:
        print(
            f"money branch coverage is {covered_count}/{branch_count}; expected 100%",
            file=sys.stderr,
        )
        return 1

    print(f"money branch coverage is {covered_count}/{branch_count} (100%)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
