#!/usr/bin/env python3
"""Check that a fare-solver wheel is abi3, typed, and dependency-free."""

from __future__ import annotations

import email
from pathlib import Path
import re
import sys
import zipfile


REQUIRED_PACKAGE_FILES = {
    "fare_solver/__init__.py",
    "fare_solver/__init__.pyi",
    "fare_solver/py.typed",
}


def fail(message: str) -> int:
    """Print one packaging failure and return an unsuccessful exit status."""
    print(message, file=sys.stderr)
    return 1


def main() -> int:
    """Validate one wheel path passed on the command line."""
    if len(sys.argv) != 2:
        return fail("usage: check-python-wheel.py <wheel>")

    wheel = Path(sys.argv[1])
    if not re.search(r"-cp310-abi3-", wheel.name):
        return fail(f"wheel is not tagged for CPython 3.10+ abi3: {wheel.name}")

    with zipfile.ZipFile(wheel) as archive:
        names = set(archive.namelist())
        missing = sorted(REQUIRED_PACKAGE_FILES - names)
        if missing:
            return fail(f"wheel is missing typed package files: {', '.join(missing)}")
        if not any(
            name.startswith("fare_solver/_fare_solver.")
            and name.endswith((".so", ".pyd", ".dylib"))
            for name in names
        ):
            return fail("wheel is missing the native fare_solver._fare_solver extension")

        metadata_paths = [name for name in names if name.endswith(".dist-info/METADATA")]
        if len(metadata_paths) != 1:
            return fail(f"expected one METADATA file, found {len(metadata_paths)}")
        metadata = email.message_from_bytes(archive.read(metadata_paths[0]))

    if metadata.get("Name") != "fare-solver":
        return fail(f"unexpected distribution name: {metadata.get('Name')!r}")
    if metadata.get("Requires-Python") != ">=3.10":
        return fail(f"unexpected Python requirement: {metadata.get('Requires-Python')!r}")
    if metadata.get_all("Requires-Dist"):
        return fail("wheel must have zero runtime dependencies")

    print(f"verified typed dependency-free abi3 wheel: {wheel.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
