from __future__ import annotations

import pickle

import pytest

import fare_solver as fs


def test_issue_is_immutable_json_safe_and_picklable() -> None:
    issue = fs.Issue(
        code="INVALID_MONEY",
        message="amount must use integer minor units",
        json_pointer="/products/0/price/amount_minor",
        taxonomy_id="P-01",
    )

    assert issue.to_dict() == {
        "code": "INVALID_MONEY",
        "message": "amount must use integer minor units",
        "json_pointer": "/products/0/price/amount_minor",
        "taxonomy_id": "P-01",
    }
    assert pickle.loads(pickle.dumps(issue)) == issue
    with pytest.raises(AttributeError):
        issue.code = "OTHER"  # type: ignore[misc]


def test_policy_error_exposes_source_issues_and_round_trips_through_pickle() -> None:
    issue = fs.Issue("INVALID_POLICY", "currency is required", "/currency")
    error = fs.PolicyError("policy compilation failed", [issue])

    assert isinstance(error, fs.Error)
    assert error.code == 5
    assert error.issues == (issue,)
    assert error.to_dict() == {
        "code": 5,
        "message": "policy compilation failed",
        "issues": [
            {
                "code": "INVALID_POLICY",
                "message": "currency is required",
                "json_pointer": "/currency",
                "taxonomy_id": None,
            }
        ],
    }

    restored = pickle.loads(pickle.dumps(error))
    assert type(restored) is fs.PolicyError
    assert restored.to_dict() == error.to_dict()


@pytest.mark.parametrize(
    ("error", "expected_code"),
    [
        (fs.UnsupportedFeatureError("profile rejected policy"), 11),
        (fs.EventError("event timestamp has no offset"), 9),
        (fs.BudgetExceededError("fuel exhausted"), 12),
        (fs.BudgetExceededError("profile exceeded", 11), 11),
        (fs.BudgetExceededError("memory exceeded", 13), 13),
        (fs.InternalError("invariant failed"), 15),
    ],
)
def test_typed_error_defaults_match_the_frozen_taxonomy(
    error: fs.Error, expected_code: int
) -> None:
    assert error.code == expected_code
    assert pickle.loads(pickle.dumps(error)).to_dict() == error.to_dict()


@pytest.mark.parametrize("code", [True, 0, 16, 1.0, "1"])
def test_base_error_rejects_codes_outside_the_frozen_taxonomy(code: object) -> None:
    with pytest.raises(ValueError, match="stable range 1..15"):
        fs.Error("invalid code", code)  # type: ignore[arg-type]


@pytest.mark.parametrize("code", [1, 10, 14, 15])
def test_budget_error_accepts_only_resource_bound_codes(code: int) -> None:
    with pytest.raises(ValueError, match="11, 12, or 13"):
        fs.BudgetExceededError("wrong category", code)
