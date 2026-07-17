"""Exact, deterministic fare-solver bindings."""

from dataclasses import asdict, dataclass
from typing import Any, Final

from ._fare_solver import Money, engine_version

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


__all__ = [
    "BudgetExceededError",
    "Error",
    "EventError",
    "InternalError",
    "Issue",
    "Money",
    "PolicyError",
    "UnsupportedFeatureError",
    "engine_version",
]
