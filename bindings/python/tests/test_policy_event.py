from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
from pathlib import Path
import pickle
import threading

import pytest

import fare_solver as fs


ROOT = Path(__file__).resolve().parents[3]
FLAT = ROOT / "conformance/CF-P01/flat-single"
AT = "2026-03-10T10:00:00Z"


def authored_policy() -> dict[str, object]:
    value: dict[str, object] = json.loads((FLAT / "policy.json").read_text())
    return value


def flat_events() -> list[fs.Event]:
    return [fs.Event.from_dict(value) for value in json.loads((FLAT / "events.json").read_text())]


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
    restored = fs.Policy.from_ir(path.read_bytes())
    assert restored == from_dict
    assert restored.currency == from_dict.currency
    assert restored.timezone == from_dict.timezone
    assert restored.tzdb_version == from_dict.tzdb_version
    assert restored.certificate == from_dict.certificate
    restored.certificate["profile"] = "modified-copy"
    assert restored.certificate == from_dict.certificate
    assert fs.Policy.from_ir_path(path) == from_dict
    assert fs.Policy.from_json_path(FLAT / "policy.json") == from_dict
    assert fs.Policy.from_yaml_path(FLAT / "policy.json") == from_dict
    assert fs.Policy.from_yaml(json.dumps(value)) == from_dict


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
        setattr(first, "_canonical", "{}")


def test_naive_datetime_and_offsetless_string_fail_immediately() -> None:
    with pytest.raises(fs.EventError, match="naive datetime"):
        fs.Event.validate(at=datetime(2026, 3, 10, 8))
    with pytest.raises(fs.EventError, match="explicit UTC offset"):
        fs.Event.validate(at="2026-03-10T08:00:00")


def test_solve_returns_engine_decision_without_python_fare_logic() -> None:
    policy = fs.Policy.from_dict(authored_policy())
    decision = fs.solve(policy, flat_events(), at=AT)

    assert decision.total == fs.Money(300, "EUR")
    copy = decision.to_dict()
    copy["settlement_instruction"]["amount"]["minor_units"] = 0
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


def test_one_policy_supports_concurrent_and_batched_histories() -> None:
    policy = fs.Policy.from_ir_path(FLAT / "compiled-ir.bin")
    first = flat_events()
    other = [fs.Event.from_dict({**first[0].to_dict(), "event_id": "evt_test_other"})]
    histories = [first, other] * 4
    with ThreadPoolExecutor(max_workers=4) as pool:
        futures = [pool.submit(fs.solve, policy, events, at=AT) for events in histories]
        expected = [future.result() for future in futures]

    assert expected[0].to_dict() == json.loads((FLAT / "expected-decision.json").read_text())
    assert expected[1] != expected[0]
    assert fs.simulate(policy, iter(histories), at=AT) == expected
    bad = [fs.Event.from_dict({"occurred_at": AT})]
    with pytest.raises(fs.EventError):
        fs.simulate(policy, [first, bad], at=AT)
    results = fs.simulate(policy, [first, bad, other], at=AT, on_error="collect")
    assert results[0] == expected[0]
    assert isinstance(results[1], fs.EventError)
    assert results[2] == expected[1]


def test_ir_execution_errors_are_deferred_to_nonempty_batches() -> None:
    ir = (FLAT / "compiled-ir.bin").read_bytes()
    policy = fs.Policy.from_ir(ir.replace(b'"ir_version":"1"', b'"ir_version":"2"'))
    assert fs.simulate(policy, [], at=AT) == []
    with pytest.raises(fs.EventError, match="OUT_OF_PROFILE"):
        fs.solve(policy, flat_events(), at=AT)
    with pytest.raises(fs.EventError, match="OUT_OF_PROFILE"):
        fs.simulate(policy, [flat_events()], at=AT)


def test_python_path_reproduces_complete_corpus() -> None:
    corpus = ROOT / "conformance"
    assert fs.conformance.run(corpus) == len(list(corpus.glob("CF-*/*/case.json")))


def test_simulate_detaches_the_gil_for_independent_histories() -> None:
    policy = fs.Policy.from_dict(authored_policy())
    histories = [flat_events()] * 500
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
        results = fs.simulate(policy, histories, at=AT)
    finally:
        running.clear()
        thread.join()
    assert len(results) == len(histories)
    assert progress[0] > before


def test_edge_bytes_and_boundary_codes() -> None:
    policy = fs.Policy.from_ir_path(FLAT / "compiled-ir.bin")
    policy.prepare_requests()
    policy.prepare_requests()
    data = {
        "request_id": "req_test_1",
        "compiled_ir_digest": policy.ir_digest,
        "evaluation_time": AT,
        "events": [event.to_dict() for event in flat_events()],
    }
    solved = fs.solve_request(policy, json.dumps(data).encode())
    expected = json.loads((FLAT / "expected-decision.json").read_text())
    assert solved == json.dumps(expected, sort_keys=True, separators=(",", ":")).encode()
    data["compiled_ir_digest"] = "wrong"
    with pytest.raises(fs.Error) as failure:
        fs.solve_request(policy, json.dumps(data).encode())
    assert failure.value.code == 6
