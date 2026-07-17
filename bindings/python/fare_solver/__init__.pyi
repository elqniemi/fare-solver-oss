"""Public typing surface for fare-solver."""

from typing import Any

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

def engine_version() -> str: ...
