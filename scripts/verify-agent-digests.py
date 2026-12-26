#!/usr/bin/env python3
"""Independently reproduce FAIP RFC 8785 digest and byte-equality fixtures."""

from __future__ import annotations

import base64
import sys
from pathlib import Path

from canonical_json import canonicalize, digest, digest_bytes, load

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "conformance" / "agent"


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def main() -> None:
    call = load(FIXTURES / "mcp-tool-call.json")
    outcome = call["result"]["structuredContent"]
    require(digest(call["params"]["arguments"]) == outcome["request_digest"],
            "MCP request digest")
    payload = canonicalize(outcome["payload"])
    require(digest_bytes(payload) == outcome["result_digest"], "MCP result digest")
    mapping = load(FIXTURES / "a2a-task-artifact.json")
    artifact = mapping["completed_task"]["artifacts"][0]
    raw = base64.b64decode(artifact["parts"][0]["raw"], validate=True)
    require(raw == payload, "A2A artifact changed typed result bytes")

    hostile = load(FIXTURES / "hostile-metadata.json")
    require(digest(hostile["typed_request"]["arguments"]) ==
            hostile["expected"]["arguments_digest"], "hostile metadata changed typed arguments")

    invalid = load(FIXTURES / "structured-validation.json")
    require(digest(invalid["arguments"]) == invalid["outcome"]["request_digest"],
            "validation request digest")
    require(digest(invalid["outcome"]["error"]) == invalid["outcome"]["result_digest"],
            "validation failure digest")

    fixture = load(FIXTURES / "byte-preserving-decision.json")
    source_bytes = canonicalize(load(ROOT / fixture["source"]))
    require(digest_bytes(source_bytes) == fixture["canonical_digest"], "canonical decision digest")
    for label, encoded in (
        ("fixture", fixture["canonical_base64"]),
        ("MCP", fixture["mcp_resource"]["blob"]),
        ("A2A", fixture["a2a_artifact_part"]["raw"]),
    ):
        require(base64.b64decode(encoded, validate=True) == source_bytes,
                f"{label} decision bytes")

    print("independent FAIP RFC 8785 proof valid: 6 digests, 4 byte carriers")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError) as error:
        print(f"FAIP digest proof failed: {error}", file=sys.stderr)
        raise SystemExit(1) from error
