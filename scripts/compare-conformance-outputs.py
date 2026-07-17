#!/usr/bin/env python3
"""Compare native and Wasm case bytes with the canonical hand-authored corpus."""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import NoReturn

from canonical_json import canonicalize, load


class GateError(RuntimeError):
    """Base conformance gate failure."""


class ByteMismatch(GateError):
    """A runner emitted bytes that differ from the expected Decision."""


def output_name(identity: str) -> str:
    """Return the closed output filename for one case identity."""
    return identity.replace("/", "__") + ".decision.jcs.json"


def expected_outputs(corpus: Path) -> dict[str, bytes]:
    """Canonicalize every hand-authored expected Decision in deterministic order."""
    outputs: dict[str, bytes] = {}
    for family in sorted(path for path in corpus.iterdir() if path.is_dir()):
        for case in sorted(path for path in family.iterdir() if path.is_dir()):
            identity = f"{family.name}/{case.name}"
            outputs[output_name(identity)] = canonicalize(
                load(case / "expected-decision.json")
            )
    if not outputs:
        raise GateError("conformance corpus contains no cases")
    return outputs


def runner_outputs(directory: Path) -> dict[str, bytes]:
    """Read a runner output directory as an exact closed set."""
    if not directory.is_dir():
        raise GateError(f"runner output directory is missing: {directory}")
    return {
        path.name: path.read_bytes()
        for path in sorted(directory.iterdir())
        if path.is_file()
    }


def mismatch(label: str, filename: str, expected: bytes, actual: bytes) -> NoReturn:
    limit = min(len(expected), len(actual))
    offset = next((index for index in range(limit) if expected[index] != actual[index]), limit)
    raise ByteMismatch(
        f"{label}/{filename}: byte mismatch at offset {offset}; "
        f"expected_length={len(expected)}, actual_length={len(actual)}"
    )


def compare(corpus: Path, native_directory: Path, wasm_directory: Path) -> int:
    """Require expected, native, and Wasm outputs to be byte-identical."""
    expected = expected_outputs(corpus)
    native = runner_outputs(native_directory)
    wasm = runner_outputs(wasm_directory)
    expected_names = set(expected)
    for label, outputs in (("native", native), ("wasm", wasm)):
        if set(outputs) != expected_names:
            raise GateError(
                f"{label}: output set differs; missing={sorted(expected_names - set(outputs))}, "
                f"extra={sorted(set(outputs) - expected_names)}"
            )
    for filename, expected_bytes in expected.items():
        if native[filename] != expected_bytes:
            mismatch("native", filename, expected_bytes, native[filename])
        if wasm[filename] != expected_bytes:
            mismatch("wasm", filename, expected_bytes, wasm[filename])
        if native[filename] != wasm[filename]:
            mismatch("native-vs-wasm", filename, native[filename], wasm[filename])
    return len(expected)


def parse_arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("corpus", type=Path)
    parser.add_argument("native_outputs", type=Path)
    parser.add_argument("wasm_outputs", type=Path)
    parser.add_argument(
        "--expect-mismatch",
        action="store_true",
        help="prove the equality comparator rejects a deliberately divergent build",
    )
    return parser.parse_args()


def main() -> None:
    arguments = parse_arguments()
    if arguments.expect_mismatch:
        try:
            compare(arguments.corpus, arguments.native_outputs, arguments.wasm_outputs)
        except ByteMismatch as error:
            print(f"deliberate divergence rejected: {error}")
            return
        raise SystemExit("deliberately divergent build unexpectedly passed byte equality")
    try:
        count = compare(
            arguments.corpus, arguments.native_outputs, arguments.wasm_outputs
        )
    except GateError as error:
        raise SystemExit(str(error)) from error
    print(f"conformance byte equality: {count} cases match expected, native, and Wasm")


if __name__ == "__main__":
    main()

