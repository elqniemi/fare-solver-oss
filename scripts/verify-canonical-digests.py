#!/usr/bin/env python3
"""Independently reproduce the canonical JSON digest fixtures."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

from canonical_json import CanonicalJsonError, canonicalize, digest, load, loads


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
    policy = load(FIXTURES / expected["authored_policy"]["source"])
    equivalent = load(FIXTURES / expected["authored_policy"]["equivalent_source"])
    if policy != equivalent:
        raise SystemExit("authored policy formatting fixture changed semantic content")

    policy_digest = digest(policy)
    equivalent_digest = digest(equivalent)
    require_equal("authored policy", policy_digest, expected["authored_policy"]["digest"])
    require_equal("reformatted policy", equivalent_digest, policy_digest)

    ir_path = FIXTURES / expected["compiled_ir"]["source"]
    ir_digest = "sha256:" + hashlib.sha256(ir_path.read_bytes()).hexdigest()
    require_equal("compiled IR", ir_digest, expected["compiled_ir"]["digest"])

    epoch = load(FIXTURES / expected["price_epoch"]["source"])
    require_equal("price epoch", digest(epoch), expected["price_epoch"]["digest"])

    utf16_order = canonicalize({"\ue000": 2, "\U00010000": 1}).decode("utf-8")
    require_equal("UTF-16 property ordering", utf16_order, '{"\U00010000":1,"\ue000":2}')
    require_rejected("duplicate names", '{"a":1,"a":2}')
    require_rejected("floating point", '{"amount":1.5}')
    require_rejected("unsafe integer", '{"amount":9007199254740992}')

    print("canonical digests: policy formatting invariant; policy, IR, and epoch fixtures match")


if __name__ == "__main__":
    main()

