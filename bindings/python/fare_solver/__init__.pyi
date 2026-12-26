"""Public typing surface for fare-solver."""

from datetime import datetime
from os import PathLike
from typing import Any, Iterable, Literal, Sequence

class Issue:
    @property
    def code(self) -> str: ...
    @property
    def message(self) -> str: ...
    @property
    def json_pointer(self) -> str: ...
    @property
    def taxonomy_id(self) -> str | None: ...
    def __init__(
        self,
        code: str,
        message: str,
        json_pointer: str,
        taxonomy_id: str | None = ...,
    ) -> None: ...
    def to_dict(self) -> dict[str, Any]: ...

class Error(Exception):
    code: int
    def __init__(self, message: str, code: int) -> None: ...
    def to_dict(self) -> dict[str, Any]: ...

class PolicyError(Error):
    issues: tuple[Issue, ...]
    def __init__(
        self,
        message: str,
        issues: tuple[Issue, ...] | list[Issue] = ...,
        code: int = ...,
    ) -> None: ...

class UnsupportedFeatureError(PolicyError):
    def __init__(
        self,
        message: str,
        issues: tuple[Issue, ...] | list[Issue] = ...,
        code: int = ...,
    ) -> None: ...

class EventError(Error):
    def __init__(self, message: str, code: int = ...) -> None: ...

class BudgetExceededError(Error):
    def __init__(self, message: str, code: int = ...) -> None: ...

class InternalError(Error):
    def __init__(self, message: str, code: int = ...) -> None: ...

class Money:
    @property
    def amount_minor(self) -> int: ...
    @property
    def currency(self) -> str: ...
    def __init__(self, amount_minor: int, currency: str) -> None: ...
    def to_dict(self) -> dict[str, int | str]: ...
    def format(self, minor_digits: int = ...) -> str: ...
    def __add__(self, other: Money) -> Money: ...
    def __sub__(self, other: Money) -> Money: ...
    def __eq__(self, other: object) -> bool: ...
    def __ne__(self, other: object) -> bool: ...
    def __lt__(self, other: Money) -> bool: ...
    def __le__(self, other: Money) -> bool: ...
    def __gt__(self, other: Money) -> bool: ...
    def __ge__(self, other: Money) -> bool: ...

class Policy:
    @classmethod
    def from_json(cls, source: str) -> Policy: ...
    @classmethod
    def from_yaml(cls, source: str) -> Policy: ...
    @classmethod
    def from_dict(cls, value: dict[str, Any]) -> Policy: ...
    @classmethod
    def from_json_path(cls, path: str | PathLike[str]) -> Policy: ...
    @classmethod
    def from_yaml_path(cls, path: str | PathLike[str]) -> Policy: ...
    @classmethod
    def from_ir(cls, source: bytes) -> Policy: ...
    @classmethod
    def from_ir_path(cls, path: str | PathLike[str]) -> Policy: ...
    @property
    def digest(self) -> str: ...
    @property
    def ir_digest(self) -> str: ...
    @property
    def certificate(self) -> dict[str, Any]: ...
    @property
    def currency(self) -> str: ...
    @property
    def timezone(self) -> str: ...
    @property
    def tzdb_version(self) -> str: ...
    @property
    def ir(self) -> bytes: ...
    def prepare_requests(self) -> None: ...
    def save_ir(self, path: str | PathLike[str]) -> None: ...

class Event:
    @classmethod
    def from_dict(cls, value: dict[str, Any]) -> Event: ...
    @classmethod
    def tap_in(
        cls,
        *,
        at: str | datetime,
        stop: str | None = ...,
        zones: Sequence[str] = ...,
        mode: str = ...,
        route: str = ...,
        operator: str = ...,
        event_id: str | None = ...,
        account_ref: str = ...,
        credential_ref: str = ...,
        source_sequence: int = ...,
    ) -> Event: ...
    @classmethod
    def tap_out(cls, **kwargs: Any) -> Event: ...
    @classmethod
    def validate(cls, **kwargs: Any) -> Event: ...
    @classmethod
    def purchase(
        cls,
        *,
        at: str | datetime,
        product: str,
        quoted_price: Money | None = ...,
        event_id: str | None = ...,
        account_ref: str = ...,
        source_sequence: int = ...,
    ) -> Event: ...
    def to_dict(self) -> dict[str, Any]: ...

class LedgerEntry:
    entry_id: str
    type: str
    effective_at: str
    amount: Money | None
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]
    details: dict[str, Any]

class LedgerDelta:
    debit: Money
    credit: Money

class Entitlement:
    entitlement_ref: str
    product_ref: str
    valid_from: str
    valid_until: str

class PlanStep:
    obligation_ref: str
    action: str
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]

class ExplanationNode:
    node_id: str
    code: str
    child_node_ids: tuple[str, ...]
    rule_ids: tuple[str, ...]
    event_ids: tuple[str, ...]
    ledger_entry_ids: tuple[str, ...]

class Explanation:
    root_node_id: str
    nodes: tuple[ExplanationNode, ...]
    @property
    def summary_code(self) -> str: ...
    def for_ledger_entry(self, entry_id: str) -> tuple[ExplanationNode, ...]: ...

class Decision:
    @property
    def total(self) -> Money: ...
    @property
    def coverage_status(self) -> str: ...
    @property
    def ledger(self) -> tuple[LedgerEntry, ...]: ...
    @property
    def ledger_delta(self) -> LedgerDelta: ...
    @property
    def entitlements(self) -> tuple[Entitlement, ...]: ...
    @property
    def plan(self) -> tuple[PlanStep, ...]: ...
    @property
    def explanation(self) -> Explanation: ...
    @property
    def snapshot(self) -> bytes: ...
    def explain(self) -> str: ...
    def to_dict(self) -> dict[str, Any]: ...

def solve(
    policy: Policy,
    events: Sequence[Event],
    *,
    at: str | datetime,
    snapshot: bytes | None = ...,
    price_epochs: Sequence[object] = ...,
) -> Decision: ...

def solve_request(policy: Policy, request: bytes) -> bytes: ...

def simulate(
    policy: Policy,
    histories: Iterable[Sequence[Event]],
    *,
    at: str | datetime,
    on_error: Literal["raise", "collect"] = ...,
) -> list[Decision | Error]: ...

class _Conformance:
    def run(self, root: str | PathLike[str]) -> int: ...

conformance: _Conformance

def engine_version() -> str: ...
