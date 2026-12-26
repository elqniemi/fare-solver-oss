# Python API reference

This reference is generated from the packaged `fare_solver` type stub. The normative
behavior and error semantics are defined in [PYTHON-API.md](PYTHON-API.md).

## `Issue`

```python
class Issue
```

### `Issue.code`

Property.

```python
def code(self) -> str
```

### `Issue.message`

Property.

```python
def message(self) -> str
```

### `Issue.json_pointer`

Property.

```python
def json_pointer(self) -> str
```

### `Issue.taxonomy_id`

Property.

```python
def taxonomy_id(self) -> str | None
```

### `Issue.__init__`

Method.

```python
def __init__(self, code: str, message: str, json_pointer: str, taxonomy_id: str | None=...) -> None
```

### `Issue.to_dict`

Method.

```python
def to_dict(self) -> dict[str, Any]
```

## `Error`

```python
class Error(Exception)
```

### `Error.code`

```python
code: int
```

### `Error.__init__`

Method.

```python
def __init__(self, message: str, code: int) -> None
```

### `Error.to_dict`

Method.

```python
def to_dict(self) -> dict[str, Any]
```

## `PolicyError`

```python
class PolicyError(Error)
```

### `PolicyError.issues`

```python
issues: tuple[Issue, ...]
```

### `PolicyError.__init__`

Method.

```python
def __init__(self, message: str, issues: tuple[Issue, ...] | list[Issue]=..., code: int=...) -> None
```

## `UnsupportedFeatureError`

```python
class UnsupportedFeatureError(PolicyError)
```

### `UnsupportedFeatureError.__init__`

Method.

```python
def __init__(self, message: str, issues: tuple[Issue, ...] | list[Issue]=..., code: int=...) -> None
```

## `EventError`

```python
class EventError(Error)
```

### `EventError.__init__`

Method.

```python
def __init__(self, message: str, code: int=...) -> None
```

## `BudgetExceededError`

```python
class BudgetExceededError(Error)
```

### `BudgetExceededError.__init__`

Method.

```python
def __init__(self, message: str, code: int=...) -> None
```

## `InternalError`

```python
class InternalError(Error)
```

### `InternalError.__init__`

Method.

```python
def __init__(self, message: str, code: int=...) -> None
```

## `Money`

```python
class Money
```

### `Money.amount_minor`

Property.

```python
def amount_minor(self) -> int
```

### `Money.currency`

Property.

```python
def currency(self) -> str
```

### `Money.__init__`

Method.

```python
def __init__(self, amount_minor: int, currency: str) -> None
```

### `Money.to_dict`

Method.

```python
def to_dict(self) -> dict[str, int | str]
```

### `Money.format`

Method.

```python
def format(self, minor_digits: int=...) -> str
```

## `Policy`

```python
class Policy
```

### `Policy.from_json`

Class method.

```python
def from_json(cls, source: str) -> Policy
```

### `Policy.from_yaml`

Class method.

```python
def from_yaml(cls, source: str) -> Policy
```

### `Policy.from_dict`

Class method.

```python
def from_dict(cls, value: dict[str, Any]) -> Policy
```

### `Policy.from_json_path`

Class method.

```python
def from_json_path(cls, path: str | PathLike[str]) -> Policy
```

### `Policy.from_yaml_path`

Class method.

```python
def from_yaml_path(cls, path: str | PathLike[str]) -> Policy
```

### `Policy.from_ir`

Class method.

```python
def from_ir(cls, source: bytes) -> Policy
```

### `Policy.from_ir_path`

Class method.

```python
def from_ir_path(cls, path: str | PathLike[str]) -> Policy
```

### `Policy.digest`

Property.

```python
def digest(self) -> str
```

### `Policy.ir_digest`

Property.

```python
def ir_digest(self) -> str
```

### `Policy.certificate`

Property.

```python
def certificate(self) -> dict[str, Any]
```

### `Policy.currency`

Property.

```python
def currency(self) -> str
```

### `Policy.timezone`

Property.

```python
def timezone(self) -> str
```

### `Policy.tzdb_version`

Property.

```python
def tzdb_version(self) -> str
```

### `Policy.ir`

Property.

```python
def ir(self) -> bytes
```

### `Policy.prepare_requests`

Method.

```python
def prepare_requests(self) -> None
```

### `Policy.save_ir`

Method.

```python
def save_ir(self, path: str | PathLike[str]) -> None
```

## `Event`

```python
class Event
```

### `Event.from_dict`

Class method.

```python
def from_dict(cls, value: dict[str, Any]) -> Event
```

### `Event.tap_in`

Class method.

```python
def tap_in(cls, *, at: str | datetime, stop: str | None=..., zones: Sequence[str]=..., mode: str=..., route: str=..., operator: str=..., event_id: str | None=..., account_ref: str=..., credential_ref: str=..., source_sequence: int=...) -> Event
```

### `Event.tap_out`

Class method.

```python
def tap_out(cls, **kwargs: Any) -> Event
```

### `Event.validate`

Class method.

```python
def validate(cls, **kwargs: Any) -> Event
```

### `Event.purchase`

Class method.

```python
def purchase(cls, *, at: str | datetime, product: str, quoted_price: Money | None=..., event_id: str | None=..., account_ref: str=..., source_sequence: int=...) -> Event
```

### `Event.to_dict`

Method.

```python
def to_dict(self) -> dict[str, Any]
```

## `LedgerEntry`

```python
class LedgerEntry
```

### `LedgerEntry.entry_id`

```python
entry_id: str
```

### `LedgerEntry.type`

```python
type: str
```

### `LedgerEntry.effective_at`

```python
effective_at: str
```

### `LedgerEntry.amount`

```python
amount: Money | None
```

### `LedgerEntry.rule_ids`

```python
rule_ids: tuple[str, ...]
```

### `LedgerEntry.event_ids`

```python
event_ids: tuple[str, ...]
```

### `LedgerEntry.details`

```python
details: dict[str, Any]
```

## `LedgerDelta`

```python
class LedgerDelta
```

### `LedgerDelta.debit`

```python
debit: Money
```

### `LedgerDelta.credit`

```python
credit: Money
```

## `Entitlement`

```python
class Entitlement
```

### `Entitlement.entitlement_ref`

```python
entitlement_ref: str
```

### `Entitlement.product_ref`

```python
product_ref: str
```

### `Entitlement.valid_from`

```python
valid_from: str
```

### `Entitlement.valid_until`

```python
valid_until: str
```

## `PlanStep`

```python
class PlanStep
```

### `PlanStep.obligation_ref`

```python
obligation_ref: str
```

### `PlanStep.action`

```python
action: str
```

### `PlanStep.rule_ids`

```python
rule_ids: tuple[str, ...]
```

### `PlanStep.event_ids`

```python
event_ids: tuple[str, ...]
```

## `ExplanationNode`

```python
class ExplanationNode
```

### `ExplanationNode.node_id`

```python
node_id: str
```

### `ExplanationNode.code`

```python
code: str
```

### `ExplanationNode.child_node_ids`

```python
child_node_ids: tuple[str, ...]
```

### `ExplanationNode.rule_ids`

```python
rule_ids: tuple[str, ...]
```

### `ExplanationNode.event_ids`

```python
event_ids: tuple[str, ...]
```

### `ExplanationNode.ledger_entry_ids`

```python
ledger_entry_ids: tuple[str, ...]
```

## `Explanation`

```python
class Explanation
```

### `Explanation.root_node_id`

```python
root_node_id: str
```

### `Explanation.nodes`

```python
nodes: tuple[ExplanationNode, ...]
```

### `Explanation.summary_code`

Property.

```python
def summary_code(self) -> str
```

### `Explanation.for_ledger_entry`

Method.

```python
def for_ledger_entry(self, entry_id: str) -> tuple[ExplanationNode, ...]
```

## `Decision`

```python
class Decision
```

### `Decision.total`

Property.

```python
def total(self) -> Money
```

### `Decision.coverage_status`

Property.

```python
def coverage_status(self) -> str
```

### `Decision.ledger`

Property.

```python
def ledger(self) -> tuple[LedgerEntry, ...]
```

### `Decision.ledger_delta`

Property.

```python
def ledger_delta(self) -> LedgerDelta
```

### `Decision.entitlements`

Property.

```python
def entitlements(self) -> tuple[Entitlement, ...]
```

### `Decision.plan`

Property.

```python
def plan(self) -> tuple[PlanStep, ...]
```

### `Decision.explanation`

Property.

```python
def explanation(self) -> Explanation
```

### `Decision.snapshot`

Property.

```python
def snapshot(self) -> bytes
```

### `Decision.explain`

Method.

```python
def explain(self) -> str
```

### `Decision.to_dict`

Method.

```python
def to_dict(self) -> dict[str, Any]
```

## `solve`

```python
def solve(policy: Policy, events: Sequence[Event], *, at: str | datetime, snapshot: bytes | None=..., price_epochs: Sequence[object]=...) -> Decision
```

## `solve_request`

```python
def solve_request(policy: Policy, request: bytes) -> bytes
```

## `simulate`

```python
def simulate(policy: Policy, histories: Iterable[Sequence[Event]], *, at: str | datetime, on_error: Literal['raise', 'collect']=...) -> list[Decision | Error]
```

## `conformance`

```python
conformance: _Conformance
```

## `engine_version`

```python
def engine_version() -> str
```
