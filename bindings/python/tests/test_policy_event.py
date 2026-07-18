from __future__ import annotations

from datetime import datetime, timezone
import json
from pathlib import Path
import pickle
import threading

import pytest

import fare_solver as fs


ROOT = Path(__file__).resolve().parents[3]


def authored_policy() -> dict[str, object]:
    path = ROOT / "conformance/CF-P01/flat-single/policy.json"
    value: dict[str, object] = json.loads(path.read_text())
    return value


def test_policy_compiles_through_rust_and_exposes_exact_metadata(tmp_path: Path) -> None:
    value = authored_policy()
    from_dict = fs.Policy.from_dict(value)
    from_json = fs.Policy.from_json(json.dumps(value, indent=2))

    assert from_dict.digest == from_json.digest
    assert from_dict.ir_digest == from_json.ir_digest
    assert from_dict.ir == from_json.ir
    assert from_dict.currency == "EUR"
    assert from_dict.timezone == "Europe/Amsterdam"
    assert from_dict.tzdb_version == "2026a"
    assert from_dict.certificate["profile"] == "real-time-m1"
    assert repr(from_dict).startswith("Policy(digest='sha256:")

    path = tmp_path / "policy.fsir"
    from_dict.save_ir(path)
    assert path.read_bytes() == from_dict.ir
    assert fs.Policy.from_ir(path.read_bytes()) == from_dict
    assert fs.Policy.from_ir_path(path) == from_dict
    assert fs.Policy.from_json_path(
        ROOT / "conformance/CF-P01/flat-single/policy.json"
    ) == from_dict


def test_policy_errors_keep_machine_readable_source_locations() -> None:
    value = authored_policy()
    value["currency"] = "eur"
    with pytest.raises(fs.PolicyError) as raised:
        fs.Policy.from_dict(value)

    assert raised.value.issues
    assert any(issue.json_pointer == "/currency" for issue in raised.value.issues)


def test_event_is_immutable_deterministic_and_picklable() -> None:
    first = fs.Event.validate(
        at=datetime(2026, 3, 10, 8, tzinfo=timezone.utc),
        zones=["A"],
        source_sequence=1,
    )
    second = fs.Event.validate(
        at="2026-03-10T08:00:00+00:00", zones=["A"], source_sequence=1
    )

    assert first == second
    assert pickle.loads(pickle.dumps(first)) == first
    value = first.to_dict()
    value["event_id"] = "mutated-copy"
    assert first.to_dict()["event_id"] != "mutated-copy"
    with pytest.raises(AttributeError):
        first._canonical = "{}"  # type: ignore[misc]


def test_naive_datetime_and_offsetless_string_fail_immediately() -> None:
    with pytest.raises(fs.EventError, match="naive datetime"):
        fs.Event.validate(at=datetime(2026, 3, 10, 8))
    with pytest.raises(fs.EventError, match="explicit UTC offset"):
        fs.Event.validate(at="2026-03-10T08:00:00")


def test_solve_returns_engine_decision_without_python_fare_logic() -> None:
    policy = fs.Policy.from_dict(authored_policy())
    event_path = ROOT / "conformance/CF-P01/flat-single/events.json"
    events = [fs.Event.from_dict(value) for value in json.loads(event_path.read_text())]
    decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")

    assert decision.total == fs.Money(300, "EUR")
    assert decision.to_dict()["settlement_instruction"]["amount"] == {
        "minor_units": 300,
        "currency": "EUR",
    }
    assert decision.coverage_status == "covered"
    assert decision.ledger[0].type == "debit"
    assert decision.ledger_delta.debit == fs.Money(300, "EUR")
    assert decision.ledger_delta.credit == fs.Money(0, "EUR")
    assert decision.plan[0].action == "purchase:SINGLE"
    assert decision.explanation.summary_code == "FLAT_FARE_SELECTED"
    assert decision.explanation.for_ledger_entry("entry_cf_p01_debit")
    assert decision.snapshot == b"\x00"
    assert pickle.loads(pickle.dumps(decision)) == decision


def test_python_path_reproduces_complete_corpus() -> None:
    assert fs.conformance.run(ROOT / "conformance") == 28


def test_simulate_detaches_the_gil_for_independent_histories() -> None:
    policy = fs.Policy.from_dict(authored_policy())
    event_path = ROOT / "conformance/CF-P01/flat-single/events.json"
    history = [fs.Event.from_dict(value) for value in json.loads(event_path.read_text())]
    histories = [history] * 500
    running = threading.Event()
    running.set()
    progress = [0]

    def worker() -> None:
        while running.is_set():
            progress[0] += 1

    thread = threading.Thread(target=worker)
    thread.start()
    before = progress[0]
    try:
        results = fs.simulate(policy, histories, at="2026-03-10T10:00:00Z")
    finally:
        running.clear()
        thread.join()
    assert len(results) == len(histories)
    assert progress[0] > before
