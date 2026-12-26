#!/usr/bin/env python3
"""Check that the fare-solver sdist is complete and free of build debris."""

from __future__ import annotations

from pathlib import Path, PurePosixPath
import sys
import tarfile


ROOT = Path(__file__).resolve().parents[1]
REQUIRED_FILES = {
    "bindings/python/Cargo.toml",
    "bindings/python/README.md",
    "bindings/python/src/lib.rs",
    "Cargo.lock",
    "Cargo.toml",
    "crates/engine/src/lib.rs",
    "crates/engine/src/m1/request.rs",
    "fare_solver/__init__.py",
    "fare_solver/__init__.pyi",
    "fare_solver/py.typed",
    "pyproject.toml",
    "spec/Cargo.toml",
    "spec/build.rs",
    "spec/src/lib.rs",
    "spec/policy.schema.json",
    "spec/fare-event.schema.json",
    *(path.relative_to(ROOT).as_posix() for path in (ROOT / "spec/proto").rglob("*.proto")),
}
FORBIDDEN_PARTS = {".git", ".venv", "__pycache__", "target"}


def fail(message: str) -> int:
    """Print one packaging failure and return an unsuccessful exit status."""
    print(message, file=sys.stderr)
    return 1


def main() -> int:
    """Validate one source-distribution path passed on the command line."""
    if len(sys.argv) != 2:
        return fail("usage: check-python-sdist.py <sdist.tar.gz>")

    sdist = Path(sys.argv[1])
    with tarfile.open(sdist, "r:gz") as archive:
        names = [PurePosixPath(member.name) for member in archive.getmembers()]

    unsafe = [path for path in names if path.is_absolute() or ".." in path.parts]
    if unsafe:
        return fail(f"sdist contains unsafe paths: {unsafe!r}")
    debris = [path for path in names if FORBIDDEN_PARTS.intersection(path.parts)]
    if debris:
        return fail(f"sdist contains checkout/build debris: {debris!r}")

    relative_names = {
        "/".join(path.parts[1:])
        for path in names
        if len(path.parts) > 1
    }
    missing = sorted(REQUIRED_FILES - relative_names)
    if missing:
        return fail(f"sdist is missing required sources: {', '.join(missing)}")

    print(f"verified clean build-complete sdist: {sdist.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
