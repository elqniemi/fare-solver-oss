"""Fare Solver's integer-only RFC 8785 canonical JSON profile."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any, NoReturn


MAX_SAFE_INTEGER = 9_007_199_254_740_991


class CanonicalJsonError(ValueError):
    """Input cannot be represented by the Fare Solver JCS profile."""


def _reject_float(value: str) -> NoReturn:
    raise CanonicalJsonError(f"floating-point JSON number is forbidden: {value}")


def _reject_constant(value: str) -> NoReturn:
    raise CanonicalJsonError(f"non-I-JSON numeric constant is forbidden: {value}")


def _object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise CanonicalJsonError(f"duplicate object name: {key!r}")
        result[key] = value
    return result


def loads(source: str) -> Any:
    """Parse JSON while rejecting duplicate keys, floats, and non-I-JSON constants."""
    value = json.loads(
        source,
        object_pairs_hook=_object,
        parse_float=_reject_float,
        parse_constant=_reject_constant,
    )
    _validate(value)
    return value


def load(path: Path) -> Any:
    """Load strict UTF-8 JSON from a file."""
    source = path.read_bytes().decode("utf-8", errors="strict")
    if source.startswith("\ufeff"):
        raise CanonicalJsonError("UTF-8 byte-order mark is forbidden")
    return loads(source)


def _validate(value: Any) -> None:
    if value is None or isinstance(value, bool):
        return
    if isinstance(value, int):
        if not -MAX_SAFE_INTEGER <= value <= MAX_SAFE_INTEGER:
            raise CanonicalJsonError(f"integer outside I-JSON safe range: {value}")
        return
    if isinstance(value, str):
        value.encode("utf-8", errors="strict")
        return
    if isinstance(value, list):
        for item in value:
            _validate(item)
        return
    if isinstance(value, dict):
        for key, item in value.items():
            if not isinstance(key, str):
                raise CanonicalJsonError("object names must be strings")
            key.encode("utf-8", errors="strict")
            _validate(item)
        return
    raise CanonicalJsonError(f"unsupported JSON value: {type(value).__name__}")


def _ordered(value: Any) -> Any:
    # ASCII sorts identically in Python and UTF-16. JCS requires UTF-16 for other names.
    if isinstance(value, dict):
        if all(map(str.isascii, value)):
            keys = sorted(value)
        else:
            keys = sorted(value, key=lambda key: key.encode("utf-16-be"))
        return {key: _ordered(value[key]) for key in keys}
    if isinstance(value, list):
        return [_ordered(item) for item in value]
    return value


def canonicalize(value: Any) -> bytes:
    """Return canonical UTF-8 bytes for an already parsed JSON value."""
    _validate(value)
    return json.dumps(_ordered(value), ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def digest_bytes(data: bytes) -> str:
    """Hash exact bytes, including any binary IR framing."""
    return "sha256:" + hashlib.sha256(data).hexdigest()


def digest(value: Any) -> str:
    """Return the lowercase labeled SHA-256 digest of canonical JSON bytes."""
    return digest_bytes(canonicalize(value))

