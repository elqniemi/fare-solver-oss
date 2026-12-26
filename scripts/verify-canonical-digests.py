#!/usr/bin/env python3
"""Independently reproduce the canonical JSON digest fixtures."""

from __future__ import annotations

import json
from pathlib import Path

from canonical_json import CanonicalJsonError, canonicalize, digest, digest_bytes, load, loads


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "spec" / "fixtures" / "canonical-json"


def require_equal(label: str, actual: str, expected: str) -> None:
    if actual != expected:
        raise SystemExit(f"{label}: expected {expected}, got {actual}")


def require_rejected(label: str, source: str) -> None:
    try:
        loads(source)
    except (CanonicalJsonError, json.JSONDecodeError, UnicodeError):
        return
    raise SystemExit(f"canonical JSON negative fixture accepted: {label}")


def main() -> None:
    expected = load(FIXTURES / "expected-digests.json")
    policy = canonicalize(load(FIXTURES / expected["authored_policy"]["source"]))
    equivalent = canonicalize(load(FIXTURES / expected["authored_policy"]["equivalent_source"]))
    if policy != equivalent:
        raise SystemExit("authored policy formatting fixture changed canonical bytes")
    require_equal("authored policy", digest_bytes(policy), expected["authored_policy"]["digest"])

    ir_path = FIXTURES / expected["compiled_ir"]["source"]
    require_equal("compiled IR", digest_bytes(ir_path.read_bytes()), expected["compiled_ir"]["digest"])

    epoch = load(FIXTURES / expected["price_epoch"]["source"])
    require_equal("price epoch", digest(epoch), expected["price_epoch"]["digest"])

    nested = [{"\ue000": "\t\x00", "\U00010000": 1}, True, None, False]
    require_equal("UTF-16 ordering and escaping", canonicalize(nested).decode("utf-8"),
                  '[{"\U00010000":1,"\ue000":"\\t\\u0000"},true,null,false]')
    require_rejected("duplicate names", '{"a":1,"a":2}')
    require_rejected("floating point", '{"amount":1.5}')
    require_rejected("unsafe integer", '{"amount":9007199254740992}')
    require_rejected("lone surrogate", '{"s":"\\ud800"}')

    print("canonical digests: policy formatting invariant; policy, IR, and epoch fixtures match")


if __name__ == "__main__":
    main()

