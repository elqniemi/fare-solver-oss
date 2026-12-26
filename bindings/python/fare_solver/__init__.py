"""Exact, deterministic fare-solver bindings."""

from __future__ import annotations

from dataclasses import asdict, dataclass
from datetime import datetime
import base64
import hashlib
import json
from os import PathLike
from typing import Any, Final, Iterable, Literal, Sequence

from ._fare_solver import (
    Money,
    Policy,
    _simulate,
    _solve,
    _solve_contract,
    engine_version,
    solve_request,
)

_MIN_ERROR_CODE: Final = 1
_MAX_ERROR_CODE: Final = 15


@dataclass(frozen=True, slots=True)
class Issue:
    """One machine-readable validation issue at a source location."""

    code: str
    message: str
    json_pointer: str
    taxonomy_id: str | None = None

    def to_dict(self) -> dict[str, Any]:
        """Return the issue in the JSON-safe engine boundary shape."""

        return asdict(self)


class Error(Exception):
    """Base exception carrying a stable engine error code."""

    __slots__ = ("code",)

    def __init__(self, message: str, code: int) -> None:
        if type(code) is not int or not _MIN_ERROR_CODE <= code <= _MAX_ERROR_CODE:
            raise ValueError("code must be an integer in the stable range 1..15")
        super().__init__(message)
        self.code = code

    def to_dict(self) -> dict[str, Any]:
        """Return the exception in the JSON-safe engine error shape."""

        return {"code": self.code, "message": str(self)}

    def __reduce__(self) -> tuple[type[Error], tuple[str, int]]:
        return type(self), (str(self), self.code)


class PolicyError(Error):
    """Authored or compiled policy validation failed."""

    __slots__ = ("issues",)

    def __init__(
        self,
        message: str,
        issues: tuple[Issue, ...] | list[Issue] = (),
        code: int = 5,
    ) -> None:
        super().__init__(message, code)
        self.issues = tuple(issues)

    def to_dict(self) -> dict[str, Any]:
        """Return the policy failure and all source-located issues."""

        result = super().to_dict()
        result["issues"] = [issue.to_dict() for issue in self.issues]
        return result

    def __reduce__(
        self,
    ) -> tuple[type[PolicyError], tuple[str, tuple[Issue, ...], int]]:
        return type(self), (str(self), self.issues, self.code)


class UnsupportedFeatureError(PolicyError):
    """A valid policy uses constructs outside the requested profile."""

    def __init__(
        self,
        message: str,
        issues: tuple[Issue, ...] | list[Issue] = (),
        code: int = 11,
    ) -> None:
        super().__init__(message, issues, code)


class EventError(Error):
    """An input event is invalid."""

    def __init__(self, message: str, code: int = 9) -> None:
        super().__init__(message, code)


class BudgetExceededError(Error):
    """An exact execution profile, fuel, or memory bound was exceeded."""

    def __init__(self, message: str, code: int = 12) -> None:
        if code not in (11, 12, 13):
            raise ValueError("BudgetExceededError code must be 11, 12, or 13")
        super().__init__(message, code)


class InternalError(Error):
    """An engine invariant failed at the language boundary."""

    def __init__(self, message: str, code: int = 15) -> None:
        if code != 15:
            raise ValueError("InternalError code must be 15")
        super().__init__(message, code)


def _timestamp(value: str | datetime) -> str:
    if isinstance(value, datetime):
        if value.utcoffset() is None:
            raise EventError(
                "naive datetime is forbidden; an explicit UTC offset is required"
            )
        return value.isoformat()
    if not isinstance(value, str):
        raise EventError("timestamp must be an RFC 3339 string or aware datetime")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as error:
        raise EventError(f"timestamp is not RFC 3339: {error}") from error
    if parsed.utcoffset() is None:
        raise EventError("timestamp requires an explicit UTC offset")
    return value


class Event:
    """Immutable canonical fare event value with deterministic conveniences."""

    __slots__ = ("_canonical",)

    def __init__(self, canonical: str) -> None:
        # Histories concatenate these complete JSON objects without reparsing them.
        value = json.loads(canonical)
        if not isinstance(value, dict):
            raise EventError("event value must be a dict")
        occurred_at = value.get("occurred_at")
        if not isinstance(occurred_at, str):
            raise EventError("event occurred_at must be an RFC 3339 string")
        _timestamp(occurred_at)
        object.__setattr__(self, "_canonical", canonical)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("Event is immutable")

    @classmethod
    def from_dict(cls, value: dict[str, Any]) -> Event:
        if type(value) is not dict:
            raise EventError("event value must be a dict")
        return cls(json.dumps(value, allow_nan=False, sort_keys=True, separators=(",", ":")))

    @classmethod
    def _validation(
        cls,
        kind: str,
        *,
        at: str | datetime,
        stop: str | None = None,
        zones: list[str] | tuple[str, ...] = (),
        mode: str = "bus",
        route: str = "route-test",
        operator: str = "operator-test",
        event_id: str | None = None,
        account_ref: str = "account-test",
        credential_ref: str = "credential-test",
        source_sequence: int = 0,
    ) -> Event:
        occurred_at = _timestamp(at)
        if not event_id:
            seed = json.dumps(
                [kind, occurred_at, stop, list(zones), mode, route, operator, source_sequence],
                separators=(",", ":"),
            )
            event_id = "evt_python_" + hashlib.sha256(seed.encode()).hexdigest()[:20]
        service: dict[str, Any] = {
            "operator_ref": operator,
            "mode": mode,
            "route_ref": route,
        }
        if stop is not None:
            service["stop_ref"] = stop
        if zones:
            service["zone_refs"] = list(zones)
        return cls.from_dict(
            {
                "schema_version": "1",
                "event_id": event_id,
                "account_ref": account_ref,
                "credential_ref": credential_ref,
                "event_type": kind,
                "occurred_at": occurred_at,
                "source": {
                    "source_id": "python-api",
                    "source_sequence": source_sequence,
                },
                "service": service,
                "event_data": {"kind": kind, "validator_ref": "python-api"},
            }
        )

    @classmethod
    def tap_in(cls, **kwargs: Any) -> Event:
        return cls._validation("tap_in", **kwargs)

    @classmethod
    def tap_out(cls, **kwargs: Any) -> Event:
        return cls._validation("tap_out", **kwargs)

    @classmethod
    def validate(cls, **kwargs: Any) -> Event:
        return cls._validation("validate", **kwargs)

    @classmethod
    def purchase(
        cls,
        *,
        at: str | datetime,
        product: str,
        quoted_price: Money | None = None,
        event_id: str | None = None,
        account_ref: str = "account-test",
        source_sequence: int = 0,
    ) -> Event:
        occurred_at = _timestamp(at)
        if not event_id or quoted_price is not None:
            seed = f"purchase\0{occurred_at}\0{product}\0{source_sequence}"
            stable_id = hashlib.sha256(seed.encode()).hexdigest()[:20]
            event_id = event_id or f"evt_python_{stable_id}"
        value: dict[str, Any] = {
            "schema_version": "1",
            "event_id": event_id,
            "account_ref": account_ref,
            "event_type": "purchase",
            "occurred_at": occurred_at,
            "source": {"source_id": "python-api", "source_sequence": source_sequence},
            "event_data": {"kind": "purchase", "product_ref": product, "quantity": 1},
        }
        if quoted_price is not None:
            value["quoted_price"] = {
                "quote_ref": f"quote_python_{stable_id}",
                "amount": {
                    "minor_units": quoted_price.amount_minor,
                    "currency": quoted_price.currency,
                },
                "valid_from": occurred_at,
                "valid_until": occurred_at,
                "product_ref": product,
                "price_epoch_digest": "sha256:" + "0" * 64,
            }
        return cls.from_dict(value)

    def to_dict(self) -> dict[str, Any]:
        return json.loads(self._canonical)

    def __repr__(self) -> str:
        value = self.to_dict()
        return f"Event(event_id={value['event_id']!r}, event_type={value['event_type']!r})"

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Event) and self._canonical == other._canonical

    def __reduce__(self) -> tuple[type[Event], tuple[dict[str, Any]]]:
        return type(self).from_dict, (self.to_dict(),)


@dataclass(frozen=True, slots=True)
class LedgerEntry:
    """One immutable semantic ledger entry."""

    entry_id: str
    type: str
    effective_at: str
    amount: Money | None
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]
    details: dict[str, Any]


@dataclass(frozen=True, slots=True)
class LedgerDelta:
    """Exact debit and credit totals in one decision delta."""

    debit: Money
    credit: Money


@dataclass(frozen=True, slots=True)
class Entitlement:
    """One entitlement held after the decision."""

    entitlement_ref: str
    product_ref: str
    valid_from: str
    valid_until: str


@dataclass(frozen=True, slots=True)
class PlanStep:
    """One selected action covering a fare obligation."""

    obligation_ref: str
    action: str
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class ExplanationNode:
    """One node in the causal proof graph."""

    node_id: str
    code: str
    child_node_ids: tuple[str, ...]
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]
    ledger_entry_ids: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class Explanation:
    """Walkable deterministic causal proof graph."""

    root_node_id: str
    nodes: tuple[ExplanationNode, ...]

    @property
    def summary_code(self) -> str:
        """Return the root node's stable explanation code."""

        for node in self.nodes:
            if node.node_id == self.root_node_id:
                return node.code
        raise InternalError("explanation root is absent")

    def for_ledger_entry(self, entry_id: str) -> tuple[ExplanationNode, ...]:
        """Return nodes that directly prove a ledger entry."""

        return tuple(node for node in self.nodes if entry_id in node.ledger_entry_ids)


class Decision:
    """Immutable typed view over exact canonical engine Decision bytes."""

    __slots__ = ("_canonical", "_total")

    def __init__(self, result: tuple[bytes, int, str]) -> None:
        canonical, amount_minor, currency = result
        object.__setattr__(self, "_canonical", canonical)
        object.__setattr__(self, "_total", Money(amount_minor, currency))

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("Decision is immutable")

    @classmethod
    def _from_dict(cls, value: dict[str, Any]) -> Decision:
        encoded = json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        amount = value["settlement_instruction"]["amount"]
        return cls((encoded.encode(), amount["minor_units"], amount["currency"]))

    @property
    def total(self) -> Money:
        return self._total

    @property
    def coverage_status(self) -> str:
        return str(self.to_dict()["coverage_status"])

    @property
    def ledger(self) -> tuple[LedgerEntry, ...]:
        entries = []
        for item in self.to_dict()["ledger_delta"]:
            raw_amount = item.get("amount")
            amount = (
                Money(raw_amount["minor_units"], raw_amount["currency"])
                if raw_amount is not None
                else None
            )
            entries.append(
                LedgerEntry(
                    entry_id=item["entry_id"],
                    type=item["type"],
                    effective_at=item["effective_at"],
                    amount=amount,
                    rule_ids=tuple(item["rule_ids"]),
                    event_ids=tuple(item["event_ids"]),
                    details=dict(item.get("details", {})),
                )
            )
        return tuple(entries)

    @property
    def ledger_delta(self) -> LedgerDelta:
        value = self.to_dict()
        currency = value["settlement_instruction"]["amount"]["currency"]
        totals = {"debit": 0, "credit": 0}
        for entry in value["ledger_delta"]:
            kind = entry["type"]
            if kind in totals and entry.get("amount") is not None:
                totals[kind] += entry["amount"]["minor_units"]
        return LedgerDelta(Money(totals["debit"], currency), Money(totals["credit"], currency))

    @property
    def entitlements(self) -> tuple[Entitlement, ...]:
        return tuple(Entitlement(**item) for item in self.to_dict()["entitlements"])

    @property
    def plan(self) -> tuple[PlanStep, ...]:
        return tuple(
            PlanStep(
                obligation_ref=item["obligation_ref"],
                action=item["action"],
                rule_ids=tuple(item["rule_ids"]),
                event_ids=tuple(item["event_ids"]),
            )
            for item in self.to_dict()["plan"]
        )

    @property
    def explanation(self) -> Explanation:
        value = self.to_dict()["explanation"]
        return Explanation(
            root_node_id=value["root_node_id"],
            nodes=tuple(
                ExplanationNode(
                    node_id=item["node_id"],
                    code=item["code"],
                    child_node_ids=tuple(item["child_node_ids"]),
                    rule_ids=tuple(item["rule_ids"]),
                    event_ids=tuple(item["event_ids"]),
                    ledger_entry_ids=tuple(item["ledger_entry_ids"]),
                )
                for item in value["nodes"]
            ),
        )

    @property
    def snapshot(self) -> bytes:
        return base64.b64decode(self.to_dict()["snapshot"], validate=True)

    def explain(self) -> str:
        """Render a concise non-authoritative proof tree."""

        return "\n".join(
            f"{node.code}: rules={','.join(node.rule_ids)} events={','.join(node.event_ids)}"
            for node in self.explanation.nodes
        )

    def to_dict(self) -> dict[str, Any]:
        return json.loads(self._canonical)

    def __repr__(self) -> str:
        return f"Decision(total={self.total!r}, coverage_status={self.coverage_status!r})"

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Decision) and self._canonical == other._canonical

    def __reduce__(self) -> tuple[Any, tuple[dict[str, Any]]]:
        return type(self)._from_dict, (self.to_dict(),)


def _events_json(events: Sequence[Event]) -> str:
    objects = (
        event._canonical if type(event) is Event else json.dumps(event.to_dict())
        for event in events
    )
    return "[" + ",".join(objects) + "]"


def solve(
    policy: Policy,
    events: Sequence[Event],
    *,
    at: str | datetime,
    snapshot: bytes | None = None,
    price_epochs: Sequence[object] = (),
) -> Decision:
    """Solve one explicit event history through the exact Rust engine."""

    if snapshot not in (None, b"\x00"):
        raise UnsupportedFeatureError("incremental snapshots are outside the M1 profile")
    if price_epochs:
        raise UnsupportedFeatureError("dynamic price epochs are outside the M1 profile")
    timestamp = _timestamp(at)
    return Decision(_solve(policy, _events_json(events), at=timestamp))


def simulate(
    policy: Policy,
    histories: Iterable[Sequence[Event]],
    *,
    at: str | datetime,
    on_error: Literal["raise", "collect"] = "raise",
) -> list[Decision | Error]:
    """Evaluate independent histories; exact failures are either raised or collected."""

    if on_error not in ("raise", "collect"):
        raise ValueError("on_error must be 'raise' or 'collect'")
    if on_error == "raise":
        timestamp = _timestamp(at)
        batch = [_events_json(history) for history in histories]
        return [Decision(data) for data in _simulate(policy, batch, at=timestamp)]
    results: list[Decision | Error] = []
    for history in histories:
        try:
            results.append(solve(policy, history, at=at))
        except Error as error:
            results.append(error)
    return results


class _Conformance:
    """Installed-engine conformance runner."""

    __slots__ = ()

    def run(self, root: str | PathLike[str]) -> int:
        """Run every CF vector below *root* and return the passed case count."""

        from pathlib import Path

        root_path = Path(root)
        passed = 0
        for case_path in sorted(root_path.glob("CF-*/*")):
            if not case_path.is_dir():
                continue
            manifest = json.loads((case_path / "case.json").read_text())
            policy_bytes = (case_path / "policy.json").read_bytes()
            events = json.loads((case_path / "events.json").read_text())
            by_id = {event["event_id"]: event for event in events}
            submitted = [
                by_id[event_id]
                for event_id in manifest.get("submission_order", tuple(by_id))
            ]
            actual = _solve_contract(
                policy_bytes,
                (case_path / "compiled-ir.bin").read_bytes(),
                json.dumps(submitted, sort_keys=True, separators=(",", ":")).encode(),
                manifest["evaluation_at"],
            )
            expected_value = json.loads((case_path / "expected-decision.json").read_text())
            expected = json.dumps(
                expected_value, sort_keys=True, ensure_ascii=False, separators=(",", ":")
            ).encode()
            if actual != expected:
                raise AssertionError(
                    f"conformance mismatch: {manifest['family']}/{manifest['case']}"
                )
            passed += 1
        if passed == 0:
            raise ValueError("conformance root contains no CF cases")
        return passed


conformance: Final = _Conformance()


__all__ = [
    "BudgetExceededError",
    "Decision",
    "Entitlement",
    "Error",
    "Event",
    "EventError",
    "Explanation",
    "ExplanationNode",
    "InternalError",
    "Issue",
    "Money",
    "LedgerDelta",
    "LedgerEntry",
    "PlanStep",
    "Policy",
    "PolicyError",
    "UnsupportedFeatureError",
    "engine_version",
    "conformance",
    "solve",
    "solve_request",
    "simulate",
]
