"""Strictly typed Python M1 quickstart used by documentation CI."""

from pathlib import Path
import json

import fare_solver as fs


def main() -> None:
    """Compile and solve one exact flat-fare contract."""

    case = Path("conformance/CF-P01/flat-single")
    policy = fs.Policy.from_json_path(case / "policy.json")
    raw_events: list[dict[str, object]] = json.loads((case / "events.json").read_text())
    events = [fs.Event.from_dict(event) for event in raw_events]
    decision = fs.solve(policy, events, at="2026-03-10T10:00:00Z")
    assert decision.total == fs.Money(300, "EUR")
    assert decision.ledger[0].event_ids == ("evt_cf_p01_validate",)


if __name__ == "__main__":
    main()
