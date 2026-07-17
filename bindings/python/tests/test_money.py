from __future__ import annotations

import pickle

import pytest

import fare_solver as fs


def test_money_is_an_immutable_exact_value() -> None:
    amount = fs.Money(800, "EUR")

    assert amount.amount_minor == 800
    assert amount.currency == "EUR"
    assert amount.to_dict() == {"amount_minor": 800, "currency": "EUR"}
    assert repr(amount) == "Money(amount_minor=800, currency='EUR')"
    assert pickle.loads(pickle.dumps(amount)) == amount

    with pytest.raises(AttributeError):
        amount.amount_minor = 900  # type: ignore[misc]


@pytest.mark.parametrize("amount", [8.0, True, False, "800", None])
def test_money_rejects_non_integer_minor_units(amount: object) -> None:
    with pytest.raises(fs.Error, match="integer, never bool or float") as raised:
        fs.Money(amount, "EUR")  # type: ignore[arg-type]

    assert raised.value.code == 1


@pytest.mark.parametrize("amount", [-(2**63) - 1, 2**63])
def test_money_rejects_values_outside_signed_64_bit_range(amount: int) -> None:
    with pytest.raises(fs.Error, match="signed 64-bit") as raised:
        fs.Money(amount, "EUR")

    assert raised.value.code == 1


@pytest.mark.parametrize("currency", ["eur", "EU", "EURO", "E1R", 978, None])
def test_money_rejects_invalid_currency_codes(currency: object) -> None:
    with pytest.raises(fs.Error) as raised:
        fs.Money(800, currency)  # type: ignore[arg-type]

    assert raised.value.code == 1


def test_money_arithmetic_is_checked_and_currency_safe() -> None:
    assert fs.Money(800, "EUR") + fs.Money(125, "EUR") == fs.Money(925, "EUR")
    assert fs.Money(800, "EUR") - fs.Money(925, "EUR") == fs.Money(-125, "EUR")

    with pytest.raises(fs.Error, match="currency mismatch") as mismatch:
        _ = fs.Money(800, "EUR") + fs.Money(800, "USD")
    assert mismatch.value.code == 1

    with pytest.raises(fs.Error, match="overflow") as overflow:
        _ = fs.Money(2**63 - 1, "EUR") + fs.Money(1, "EUR")
    assert overflow.value.code == 14


def test_money_ordering_requires_one_currency() -> None:
    assert fs.Money(100, "EUR") < fs.Money(200, "EUR")
    assert fs.Money(200, "EUR") >= fs.Money(200, "EUR")
    assert fs.Money(100, "EUR") != fs.Money(100, "USD")

    with pytest.raises(fs.Error, match="currency mismatch") as raised:
        _ = fs.Money(100, "EUR") < fs.Money(200, "USD")
    assert raised.value.code == 1


def test_money_format_is_integer_only_and_explicit() -> None:
    assert fs.Money(800, "EUR").format() == "8.00 EUR"
    assert fs.Money(-5, "EUR").format() == "-0.05 EUR"
    assert fs.Money(800, "JPY").format(0) == "800 JPY"
    assert fs.Money(1, "BHD").format(3) == "0.001 BHD"

    with pytest.raises(fs.Error, match="0..=9"):
        fs.Money(1, "EUR").format(10)
