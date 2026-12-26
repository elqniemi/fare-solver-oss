"""Offline tests with synthetic NetWeevil and Digitransit itineraries."""

import json
import os
import subprocess
import sys
import unittest
from importlib import import_module
from importlib.util import find_spec
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Any

from tools.transit import boardings, decode_json, quote_events

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "tools/transit/examples"
POLICY = ROOT / "conformance/CF-SYS-HSL/ab-transfer/policy.json"
FARE = Path(os.environ.get("FARE_BIN", ROOT / "target/debug/fare"))
AT = "2026-06-10T09:00:00+03:00"
PROVIDERS = ("netweevil", "digitransit")


def example(name: str) -> dict[str, Any]:
    return decode_json((EXAMPLES / f"{name}.json").read_bytes())


def cli(provider: str, *args: str, raw: str | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-m", "tools.transit", provider, *args],
        cwd=ROOT, input=raw if raw is not None else json.dumps(example(provider)),
        text=True, capture_output=True,
    )


class TransitTests(unittest.TestCase):
    def setUp(self) -> None:
        self.http = example("netweevil")
        self.net = self.http["result"]
        self.digi = example("digitransit")
        self.plan = self.digi["data"]["planConnection"]
        self.legs = self.plan["edges"][0]["node"]["legs"]
        self.coverage = example("coverage-netweevil")

    def test_equivalent_boardings_for_raw_result_http_and_graphql(self) -> None:
        rides = boardings("netweevil", self.net, feed_id="demo")
        self.assertEqual(rides, boardings("netweevil", self.http))
        self.assertEqual([r["feed_id"] for r in rides], ["demo", "demo"])
        for rows in (rides, boardings("digitransit", self.digi)):
            self.assertEqual([r["mode"] for r in rows], ["bus", "metro"])
            self.assertEqual([r["occurred_at"] for r in rows],
                             ["2026-06-10T05:00:00Z", "2026-06-10T06:00:00Z"])
            self.assertEqual([r["alighted_at"] for r in rows],
                             ["2026-06-10T05:45:00Z", "2026-06-10T06:25:00Z"])

    def test_coverage_distinguishes_two_visits_to_the_same_stop(self) -> None:
        # A loop can reach the same destination again after crossing another zone.
        self.net["legs"][3]["arrival_s"] -= 300
        self.legs[2]["end"]["scheduledTime"] = "2026-06-10T09:20:00+03:00"
        for provider, data in zip(PROVIDERS, (self.http, self.digi)):
            coverage = example(f"coverage-{provider}")
            with self.assertRaisesRegex(ValueError, "boarding 2 field alighted_at"):
                quote_events(provider, data, coverage)
            del coverage["legs"][1]["alighted_at"]
            with self.assertRaisesRegex(ValueError, "alighted_at"):
                quote_events(provider, data, coverage)

    def test_netweevil_rejects_missing_or_mismatched_feed(self) -> None:
        with self.assertRaisesRegex(ValueError, "feed_id"):
            boardings("netweevil", self.net)
        with self.assertRaisesRegex(ValueError, "feed_id"):
            boardings("netweevil", self.http, feed_id="other")
        self.http["service"]["feed_id"] = "other"
        with self.assertRaisesRegex(ValueError, "coverage"):
            quote_events("netweevil", self.http, self.coverage)
        with self.assertRaisesRegex(ValueError, "coverage"):
            quote_events("netweevil", self.net, self.coverage, feed_id="other")
        del self.http["service"]["feed_id"]
        with self.assertRaisesRegex(ValueError, "feed_id"):
            boardings("netweevil", self.http, feed_id="demo")

    def test_netweevil_distinguishes_frequency_runs_with_identical_times(self) -> None:
        # T1 runs every 30 minutes on A-C-B-A-D-B. At 08:30–08:40 the first
        # vehicle travels A-D-B while the next travels A-C-B.
        leg = {
            "leg_type": "transit", "mode": "bus", "route_id": "R", "trip_id": "T1",
            "from_id": "A", "to_id": "B", "departure_s": 30600, "arrival_s": 31200,
            "run_index": 0,
        }
        result = {
            "outcome": "scheduled", "time_context": {"time_origin_unix_s": 1778450400},
            "summary": {"boarding_count": 1}, "legs": [leg],
        }
        row = boardings("netweevil", result, feed_id="demo")[0]
        self.assertEqual(row["run_index"], 0)
        coverage = self.coverage | {"legs": [row | {"operator_ref": "op", "zone_refs": ["A", "B"]}]}
        leg["run_index"] = 1
        with self.assertRaisesRegex(ValueError, "boarding 1 field run_index"):
            quote_events("netweevil", result, coverage, feed_id="demo")
        coverage["legs"][0].update(run_index=1, zone_refs=["A", "B", "C"])
        (event,) = quote_events("netweevil", result, coverage, feed_id="demo")
        self.assertEqual(event["service"]["zone_refs"], ["A", "B", "C"])

    def test_netweevil_requires_unsigned_integer_run_index(self) -> None:
        for data in (self.net["legs"][1], self.coverage["legs"][0]):
            del data["run_index"]
            with self.assertRaisesRegex(ValueError, "run_index"):
                quote_events("netweevil", self.http, self.coverage)
            for value in (None, False, 0.0, "0", -1, 2**32):
                data["run_index"] = value
                with self.subTest(value=value), self.assertRaisesRegex(ValueError, "run_index"):
                    quote_events("netweevil", self.http, self.coverage)
            data["run_index"] = 0

    def test_netweevil_catalog_selection_needs_one_stored_feed_id(self) -> None:
        self.http["service"]["feed_id"] = "fi_hsl"
        self.assertEqual(
            boardings("netweevil", self.net, feed_id="fi_hsl"),
            boardings("netweevil", self.http),
        )
        for selector in ("catalog:fi/hsl", "catalog:fi"):
            with self.assertRaisesRegex(ValueError, "stored NetWeevil feed_id"):
                boardings("netweevil", self.net, feed_id=selector)
        self.http["service"]["feed_ids"] = ["fi_hsl", "fi_nysse"]
        with self.assertRaisesRegex(ValueError, "single NetWeevil feed"):
            boardings("netweevil", self.http)

    def test_netweevil_rejects_reroutes_with_unchanged_trip_ids_and_times(self) -> None:
        edits = {"applied": [{"edit_id": "detour", "version": 1, "base_changed": False}]}
        self.http["service"]["edits"] = edits
        for data in (self.http, self.net | {"edits": edits}):
            with self.assertRaisesRegex(ValueError, "timetable edits"):
                quote_events("netweevil", data, self.coverage, feed_id="demo")

    def test_netweevil_rejects_conflicting_sources(self) -> None:
        self.http["service"]["time_origin_unix_s"] += 86400
        with self.assertRaisesRegex(ValueError, "time_origin_unix_s"):
            boardings("netweevil", self.http)
        for index, key in [(1, "feed_id"), (1, "from_feed_id"), (2, "to_feed_id")]:
            leg = self.net["legs"][index]
            leg[key] = "other"
            with self.assertRaisesRegex(ValueError, "single-feed"):
                boardings("netweevil", self.net, feed_id="demo")
            del leg[key]

    def test_single_tap_quote_is_repeatable_and_keeps_complete_zones(self) -> None:
        self.coverage["legs"][0]["zone_refs"] = ["C", "A", "B"]
        events = quote_events("netweevil", self.http, self.coverage)
        self.coverage["legs"][0]["zone_refs"].reverse()
        self.assertEqual(events, quote_events("netweevil", self.net, self.coverage, feed_id="demo"))
        first, second = events
        self.assertEqual(first["service"], {
            "mode": "bus", "operator_ref": "operator-demo", "route_ref": "route:10",
            "origin_stop_ref": "stop:101", "destination_stop_ref": "stop:102",
            "zone_refs": ["A", "B", "C"],
        })
        self.assertEqual(first["event_data"], {"kind": "validate"})
        self.assertNotIn("quoted_price", first)
        self.assertEqual(first["event_id"], "quote:netweevil:ab-transfer-demo:0:1")
        self.assertEqual(second["source"], {
            "source_id": "quote:netweevil:ab-transfer-demo:0", "source_sequence": 2,
        })
        self.coverage["quote_id"] = "another"
        retry = quote_events("netweevil", self.http, self.coverage)
        self.assertNotEqual(first["event_id"], retry[0]["event_id"])

    def test_alternatives_are_selected_individually(self) -> None:
        self.net["alternatives"] = [{
            "alternative_index": 1, "rank": 1,
            "summary": self.net["summary"], "legs": self.net["legs"],
        }]
        self.net["legs"] = []
        self.plan["edges"].insert(0, {"node": {"legs": []}})
        for provider, data in zip(PROVIDERS, (self.http, self.digi)):
            events = quote_events(provider, data, example(f"coverage-{provider}"), itinerary=1)
            self.assertEqual(len(events), 2)
            self.assertTrue(events[0]["event_id"].endswith(":1:1"))
            for index in (-1, 2):
                with self.assertRaises(ValueError):
                    boardings(provider, data, itinerary=index)

    def test_elapsed_seconds_across_midnight_and_dst_offset_change(self) -> None:
        for leg in self.net["legs"]:
            leg["departure_s"] += 86400
            leg["arrival_s"] += 86400
        first = boardings("netweevil", self.http)[0]
        self.assertEqual(first["occurred_at"], "2026-06-11T05:00:00Z")
        self.assertEqual(first["alighted_at"], "2026-06-11T05:45:00Z")
        del self.legs[1:]
        self.legs[0]["start"]["scheduledTime"] = "2026-10-25T03:50:00+03:00"
        self.legs[0]["end"]["scheduledTime"] = "2026-10-25T03:05:00+02:00"
        first = boardings("digitransit", self.digi)[0]
        self.assertEqual(first["occurred_at"], "2026-10-25T00:50:00Z")
        self.assertEqual(first["alighted_at"], "2026-10-25T01:05:00Z")

    def test_digitransit_whole_seconds_survive_iso_serialization(self) -> None:
        coverage = example("coverage-digitransit")
        expected = quote_events("digitransit", self.digi, coverage)
        self.legs[1]["end"]["scheduledTime"] = "2026-06-10T05:55:00.000Z"
        for stamp in ("05:00:00.000Z", "08:00:00.0+03:00", "08:00:00.000000000+03:00"):
            self.legs[0]["start"]["scheduledTime"] = "2026-06-10T" + stamp
            self.assertEqual(quote_events("digitransit", self.digi, coverage), expected)
        for stamp in ("05:00:00.001Z", "05:00:00.000000001Z", "05:00:00.000", "05:00.000Z"):
            self.legs[0]["start"]["scheduledTime"] = "2026-06-10T" + stamp
            with self.subTest(stamp=stamp), self.assertRaisesRegex(ValueError, "scheduledTime"):
                boardings("digitransit", self.digi)

    def test_missing_stale_or_invalid_coverage_never_uses_endpoint_zones(self) -> None:
        for key in ("from", "to"):
            self.legs[0][key]["stop"]["zoneId"] = "A"
        for key, value in [
            ("zone_refs", []), ("zone_refs", ["A", "A"]), ("zone_refs", ["A", 2]),
            ("operator_ref", "bad id"), ("trip_id", "stale"), ("to_id", "different"),
            ("occurred_at", "2026-06-11T05:00:00Z"), ("mode", "tram"),
        ]:
            coverage = example("coverage-digitransit")
            coverage["legs"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                quote_events("digitransit", self.digi, coverage)
        coverage = example("coverage-digitransit")
        coverage["legs"].pop()
        with self.assertRaisesRegex(ValueError, "one row"):
            quote_events("digitransit", self.digi, coverage)

    def test_reject_incomplete_or_unsupported_netweevil(self) -> None:
        for key, value in [
            ("departure_s", True), ("departure_s", -1), ("departure_s", 28201),
            ("arrival_s", 28799), ("trip_id", ""), ("mode", "other"), ("leg_type", "taxi"),
        ]:
            result = example("netweevil")["result"]
            result["legs"][1][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                boardings("netweevil", result, feed_id="demo")
        changes: list[dict[str, Any]] = [
            {"outcome": "unreachable"}, {"time_context": {}}, {"summary": {"boarding_count": 1}},
            {"feeds": [{"feed_id": "extra"}]}, {"realtime": {}},
        ]
        for change in changes:
            with self.subTest(change=change), self.assertRaises(ValueError):
                boardings("netweevil", self.net | change, feed_id="demo")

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

    def test_digitransit_rejects_changed_trips_and_canceled_endpoints(self) -> None:
        ride = self.legs[0]
        state = ride["tripOnServiceDate"]["realTimeTripState"]
        for key in ("added", "tripPatternModified"):
            state[key] = True
            with self.assertRaisesRegex(ValueError, key):
                boardings("digitransit", self.digi)
            state[key] = False
        for call in ride["stopCalls"]:
            call["realTime"] = {"canceled": True}
            with self.assertRaisesRegex(ValueError, "canceled"):
                boardings("digitransit", self.digi)
            call["realTime"] = None

    def test_digitransit_checks_explicit_pickup_and_dropoff_restrictions(self) -> None:
        coverage = example("coverage-digitransit")
        expected = quote_events("digitransit", self.digi, coverage)
        ride = self.legs[0]
        for key in ("pickupType", "dropoffType"):
            for value in ("NONE", "CALL_AGENCY", "COORDINATE_WITH_DRIVER"):
                ride[key] = value
                with self.subTest(key=key, value=value), self.assertRaisesRegex(ValueError, key):
                    quote_events("digitransit", self.digi, coverage)
            ride[key] = None
            self.assertEqual(quote_events("digitransit", self.digi, coverage), expected)
            del ride[key]
            self.assertEqual(quote_events("digitransit", self.digi, coverage), expected)

    def test_saved_digitransit_response_needs_full_status_for_quotes(self) -> None:
        expected = boardings("digitransit", self.digi)
        coverage = example("coverage-digitransit")
        ride = self.legs[0]
        state = ride["tripOnServiceDate"]["realTimeTripState"]
        for source, key in [(ride, "stopCalls"), (state, "tripPatternModified"), (state, "added")]:
            value = source.pop(key)
            self.assertEqual(boardings("digitransit", self.digi), expected)
            with self.assertRaisesRegex(ValueError, key):
                quote_events("digitransit", self.digi, coverage)
            source[key] = value

    def test_digitransit_rejects_incomplete_call_status(self) -> None:
        endpoint = {"realTime": None}
        for calls in ([], [endpoint], [{}, endpoint], [endpoint, {"realTime": {}}]):
            self.legs[0]["stopCalls"] = calls
            with self.assertRaises(ValueError):
                quote_events("digitransit", self.digi, example("coverage-digitransit"))

    def test_cli_writes_only_json_or_fails_without_partial_events(self) -> None:
        rows = cli("netweevil", "--boardings", "--feed-id", "demo", raw=json.dumps(self.net))
        self.assertEqual(rows.returncode, 0, rows.stderr)
        self.assertEqual(json.loads(rows.stdout), boardings("netweevil", self.http))
        failed = cli("digitransit", "--coverage", str(EXAMPLES / "digitransit.json"))
        self.assertNotEqual(failed.returncode, 0)
        self.assertEqual(failed.stdout, "")
        self.assertIn("legs", failed.stderr)
        self.assertNotIn("Traceback", failed.stderr)

    def test_cli_rejects_duplicate_response_and_coverage_keys(self) -> None:
        response = json.dumps(self.http).replace('"mode": "bus"', '"mode": "tram", "mode": "bus"')
        coverage = json.dumps(self.coverage).replace(
            '"zone_refs":', '"zone_refs": ["C"], "zone_refs":'
        )
        with TemporaryDirectory() as directory:
            path = Path(directory) / "coverage.json"
            path.write_text(coverage, encoding="utf-8")
            for result in (
                cli("netweevil", "--boardings", raw=response),
                cli("netweevil", "--coverage", str(path)),
            ):
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "")
                self.assertIn("duplicate JSON", result.stderr)

    @unittest.skipUnless(find_spec("jsonschema"), "install the spec test requirements")
    def test_fare_event_schema(self) -> None:
        schema = json.loads((ROOT / "spec/fare-event.schema.json").read_text())
        validator = import_module("jsonschema").Draft202012Validator(schema)
        for provider in PROVIDERS:
            for event in quote_events(provider, example(provider), example(f"coverage-{provider}")):
                validator.validate(event)

    @unittest.skipUnless(find_spec("fare_solver"), "install the Python bindings")
    def test_python_and_edge_solvers_reuse_ab_single(self) -> None:
        fs = import_module("fare_solver")
        policy = fs.Policy.from_json_path(POLICY)
        for provider in PROVIDERS:
            rows = quote_events(provider, example(provider), example(f"coverage-{provider}"))
            decision = fs.solve(policy, [fs.Event.from_dict(row) for row in rows], at=AT)
            self.assertEqual(decision.total.to_dict(), {"amount_minor": 320, "currency": "EUR"})
            request = json.dumps({
                "request_id": f"test-{provider}",
                "compiled_ir_digest": policy.ir_digest,
                "evaluation_time": AT,
                "events": rows,
            }).encode()
            result = fs.solve_request(policy, request)
            self.assertEqual(json.loads(result), decision.to_dict())
            self.assertEqual(fs.solve_request(policy, request), result)

    @unittest.skipUnless(FARE.is_file(), "build fare-solver-cli or set FARE_BIN")
    def test_cli_solver_reuses_ab_single(self) -> None:
        for provider in PROVIDERS:
            events = cli(provider, "--coverage", str(EXAMPLES / f"coverage-{provider}.json"))
            self.assertEqual(events.returncode, 0, events.stderr)
            solved = subprocess.run(
                [FARE, "solve", POLICY, "-", "--at", AT],
                text=True, input=events.stdout, capture_output=True, check=True,
            )
            amount = json.loads(solved.stdout)["settlement_instruction"]["amount"]
            self.assertEqual(amount, {"minor_units": 320, "currency": "EUR"})
