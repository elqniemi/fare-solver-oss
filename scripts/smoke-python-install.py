#!/usr/bin/env python3
"""Smoke-test an installed fare-solver wheel or sdist build."""

from __future__ import annotations

from importlib.resources import files

import fare_solver


def main() -> None:
    """Check import, engine linkage, and typed-package data."""
    assert fare_solver.engine_version() == "0.1.0"
    package_files = files("fare_solver")
    assert package_files.joinpath("py.typed").is_file()
    assert package_files.joinpath("__init__.pyi").is_file()
    print("installed fare_solver 0.1.0 extension and typing files are usable")


if __name__ == "__main__":
    main()
