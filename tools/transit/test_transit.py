"""Offline tests with synthetic NetWeevil and Digitransit itineraries."""

import json
import os
import subprocess
import sys
import unittest
from importlib import import_module
from importlib.util import find_spec
from pathlib import Path
from typing import Any

from tools.transit import boardings, quote_events

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "tools/transit/examples"
POLICY = ROOT / "conformance/CF-SYS-HSL/ab-transfer/policy.json"
FARE = Path(os.environ.get("FARE_BIN", ROOT / "target/debug/fare"))
AT = "2026-06-10T09:00:00+03:00"
PROVIDERS = ("netweevil", "digitransit")


def example(name: str) -> dict[str, Any]:
    data: dict[str, Any] = json.loads((EXAMPLES / f"{name}.json").read_text(encoding="utf-8"))
    return data


def cli(provider: str, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-m", "tools.transit", provider, *args],
        cwd=ROOT, input=json.dumps(example(provider)), text=True, capture_output=True,
    )


class TransitTests(unittest.TestCase):
    def setUp(self) -> None:
        self.net = example("netweevil")["result"]
        self.digi = example("digitransit")
        self.plan = self.digi["data"]["planConnection"]
        self.legs = self.plan["edges"][0]["node"]["legs"]
        self.coverage = example("coverage")

    def test_equivalent_boardings_for_raw_result_http_and_graphql(self) -> None:
        rides = boardings("netweevil", self.net)
        self.assertEqual(rides, boardings("netweevil", example("netweevil")))
        self.assertEqual(rides, boardings("digitransit", self.digi))
        self.assertEqual([r["mode"] for r in rides], ["bus", "metro"])
        self.assertEqual([r["occurred_at"] for r in rides],
                         ["2026-06-10T05:00:00Z", "2026-06-10T06:00:00Z"])

    def test_single_tap_quote_is_repeatable_and_keeps_complete_zones(self) -> None:
        self.net["legs"][1].update(route_id="10", from_id="101")
        self.coverage["legs"][0].update(route_id="10", from_id="101", zone_refs=["C", "A", "B"])
        events = quote_events("netweevil", self.net, self.coverage)
        self.coverage["legs"][0]["zone_refs"].reverse()
        self.assertEqual(events, quote_events("netweevil", self.net, self.coverage))
        first, second = events
        self.assertEqual(first["service"], {
            "mode": "bus", "operator_ref": "operator-demo", "route_ref": "route:10",
            "origin_stop_ref": "stop:101", "destination_stop_ref": "stop:HSL:102",
            "zone_refs": ["A", "B", "C"],
        })
        self.assertEqual(first["event_data"], {"kind": "validate"})
        self.assertNotIn("quoted_price", first)
        self.assertEqual(first["event_id"], "quote:netweevil:ab-transfer-demo:0:1")
        self.assertEqual(second["source"], {
            "source_id": "quote:netweevil:ab-transfer-demo:0", "source_sequence": 2,
        })
        self.coverage["quote_id"] = "another"
        retry = quote_events("netweevil", self.net, self.coverage)
        self.assertNotEqual(first["event_id"], retry[0]["event_id"])

    def test_alternatives_are_selected_individually(self) -> None:
        self.net["alternatives"] = [{
            "alternative_index": 1, "rank": 1,
            "summary": self.net["summary"], "legs": self.net["legs"],
        }]
        self.net["legs"] = []
        self.plan["edges"].insert(0, {"node": {"legs": []}})
        for provider, data in zip(PROVIDERS, (self.net, self.digi)):
            events = quote_events(provider, data, self.coverage, itinerary=1)
            self.assertEqual(len(events), 2)
            self.assertTrue(events[0]["event_id"].endswith(":1:1"))
            for index in (-1, 2):
                with self.assertRaises(ValueError):
                    boardings(provider, data, itinerary=index)

    def test_elapsed_seconds_across_midnight_and_dst_offset_change(self) -> None:
        for leg in self.net["legs"]:
            leg["departure_s"] += 86400
            leg["arrival_s"] += 86400
        self.assertEqual(boardings("netweevil", self.net)[0]["occurred_at"], "2026-06-11T05:00:00Z")
        del self.legs[1:]
        self.legs[0]["start"]["scheduledTime"] = "2026-10-25T03:50:00+03:00"
        self.legs[0]["end"]["scheduledTime"] = "2026-10-25T03:05:00+02:00"
        first = boardings("digitransit", self.digi)[0]
        self.assertEqual(first["occurred_at"], "2026-10-25T00:50:00Z")

    def test_missing_stale_or_invalid_coverage_never_uses_endpoint_zones(self) -> None:
        for key in ("from", "to"):
            self.legs[0][key]["stop"]["zoneId"] = "A"
        for key, value in [
            ("zone_refs", []), ("zone_refs", ["A", "A"]), ("zone_refs", ["A", 2]),
            ("operator_ref", "bad id"), ("trip_id", "stale"), ("to_id", "different"),
            ("occurred_at", "2026-06-11T05:00:00Z"), ("mode", "tram"),
        ]:
            coverage = example("coverage")
            coverage["legs"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                quote_events("digitransit", self.digi, coverage)
        self.coverage["legs"].pop()
        with self.assertRaisesRegex(ValueError, "one row"):
            quote_events("digitransit", self.digi, self.coverage)

    def test_reject_incomplete_or_unsupported_netweevil(self) -> None:
        for key, value in [
            ("departure_s", True), ("departure_s", -1), ("departure_s", 28201),
            ("arrival_s", 28799), ("trip_id", ""), ("mode", "other"), ("leg_type", "taxi"),
        ]:
            result = example("netweevil")["result"]
            result["legs"][1][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                boardings("netweevil", result)
        changes: list[dict[str, Any]] = [
            {"outcome": "unreachable"}, {"time_context": {}}, {"summary": {"boarding_count": 1}},
            {"feeds": [{"feed_id": "extra"}]}, {"realtime": {}},
        ]
        for change in changes:
            with self.subTest(change=change), self.assertRaises(ValueError):
                boardings("netweevil", self.net | change)

    def test_reject_partial_canceled_interlined_or_walk_only_graphql(self) -> None:
        with self.assertRaisesRegex(ValueError, "GraphQL"):
            boardings("digitransit", self.digi | {"errors": [{"message": "partial"}]})
        self.plan["routingErrors"] = [{"code": "NO_TRANSIT_CONNECTION"}]
        with self.assertRaisesRegex(ValueError, "routing errors"):
            boardings("digitransit", self.digi)
        self.plan["routingErrors"] = []
        ride, walk = self.legs[:2]
        for change in (
            {"start": {"scheduledTime": "2026-06-10T08:00:00"}}, {"interlineWithPreviousLeg": True},
            {"tripOnServiceDate": {"realTimeTripState": {"canceled": True}}},
            {"from": {"stop": None}}, {"mode": "TRANSIT"}, {"transitLeg": False},
        ):
            self.legs[:] = [ride | change]
            with self.subTest(change=change), self.assertRaises(ValueError):
                boardings("digitransit", self.digi)
        self.legs[:] = [walk]
        with self.assertRaisesRegex(ValueError, "no transit"):
            boardings("digitransit", self.digi)

    def test_cli_writes_only_json_or_fails_without_partial_events(self) -> None:
        rows = cli("netweevil", "--boardings")
        self.assertEqual(rows.returncode, 0, rows.stderr)
        self.assertEqual(json.loads(rows.stdout), boardings("netweevil", self.net))
        failed = cli("digitransit", "--coverage", str(EXAMPLES / "digitransit.json"))
        self.assertNotEqual(failed.returncode, 0)
        self.assertEqual(failed.stdout, "")
        self.assertIn("legs", failed.stderr)
        self.assertNotIn("Traceback", failed.stderr)

    @unittest.skipUnless(find_spec("jsonschema"), "install the spec test requirements")
    def test_fare_event_schema(self) -> None:
        schema = json.loads((ROOT / "spec/fare-event.schema.json").read_text())
        validator = import_module("jsonschema").Draft202012Validator(schema)
        for provider in PROVIDERS:
            for event in quote_events(provider, example(provider), self.coverage):
                validator.validate(event)

    @unittest.skipUnless(find_spec("fare_solver"), "install the Python bindings")
    def test_python_solver_reuses_ab_single(self) -> None:
        fs = import_module("fare_solver")
        policy = fs.Policy.from_json_path(POLICY)
        for provider in PROVIDERS:
            rows = quote_events(provider, example(provider), self.coverage)
            decision = fs.solve(policy, [fs.Event.from_dict(row) for row in rows], at=AT)
            self.assertEqual(decision.total.to_dict(), {"amount_minor": 320, "currency": "EUR"})

    @unittest.skipUnless(FARE.is_file(), "build fare-solver-cli or set FARE_BIN")
    def test_cli_solver_reuses_ab_single(self) -> None:
        for provider in PROVIDERS:
            events = cli(provider, "--coverage", str(EXAMPLES / "coverage.json"))
            self.assertEqual(events.returncode, 0, events.stderr)
            solved = subprocess.run(
                [FARE, "solve", POLICY, "-", "--at", AT],
                text=True, input=events.stdout, capture_output=True, check=True,
            )
            amount = json.loads(solved.stdout)["settlement_instruction"]["amount"]
            self.assertEqual(amount, {"minor_units": 320, "currency": "EUR"})
