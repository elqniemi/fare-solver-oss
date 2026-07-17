#!/usr/bin/env python3
"""Independently reproduce FAIP RFC 8785 digest and byte-equality fixtures."""

from __future__ import annotations

import base64
import hashlib
import json
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "conformance" / "agent"
MAX_SAFE_INTEGER = 9_007_199_254_740_991


def fail_number(value: str) -> None:
    raise ValueError(f"forbidden non-integer number: {value}")


def pairs(items: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in items:
        if key in result:
            raise ValueError(f"duplicate key: {key}")
        result[key] = value
    return result


def read(path: Path) -> Any:
    return json.loads(
        path.read_text(encoding="utf-8"),
        object_pairs_hook=pairs,
        parse_float=fail_number,
        parse_constant=fail_number,
    )


def emit(value: Any) -> str:
    if value is None:
        return "null"
    if value is True:
        return "true"
    if value is False:
        return "false"
    if isinstance(value, int):
        if abs(value) > MAX_SAFE_INTEGER:
            raise ValueError("integer outside I-JSON safe range")
        return str(value)
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    if isinstance(value, list):
        return "[" + ",".join(emit(item) for item in value) + "]"
    if isinstance(value, dict):
        names = sorted(value, key=lambda item: item.encode("utf-16-be"))
        return "{" + ",".join(f"{emit(name)}:{emit(value[name])}" for name in names) + "}"
    raise ValueError(f"unsupported JSON type: {type(value).__name__}")


def canonical(value: Any) -> bytes:
    return emit(value).encode("utf-8")


def digest(value: Any) -> str:
    return "sha256:" + hashlib.sha256(canonical(value)).hexdigest()


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def main() -> None:
    call = read(FIXTURES / "mcp-tool-call.json")
    outcome = call["result"]["structuredContent"]
    require(digest(call["params"]["arguments"]) == outcome["request_digest"],
            "MCP request digest")
    require(digest(outcome["payload"]) == outcome["result_digest"], "MCP result digest")

    invalid = read(FIXTURES / "structured-validation.json")
    require(digest(invalid["arguments"]) == invalid["outcome"]["request_digest"],
            "validation request digest")
    require(digest(invalid["outcome"]["error"]) == invalid["outcome"]["result_digest"],
            "validation failure digest")

    fixture = read(FIXTURES / "byte-preserving-decision.json")
    source = read(ROOT / fixture["source"])
    source_bytes = canonical(source)
    require(digest(source) == fixture["canonical_digest"], "canonical decision digest")
    for label, encoded in (
        ("fixture", fixture["canonical_base64"]),
        ("MCP", fixture["mcp_resource"]["blob"]),
        ("A2A", fixture["a2a_artifact_part"]["raw"]),
    ):
        require(base64.b64decode(encoded, validate=True) == source_bytes,
                f"{label} decision bytes")

    print("independent FAIP RFC 8785 proof valid: 4 digests, 3 byte carriers")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, json.JSONDecodeError) as error:
        print(f"FAIP digest proof failed: {error}", file=sys.stderr)
        raise SystemExit(1) from error
