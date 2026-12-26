"""Convert one planned itinerary into hypothetical single-tap fare events."""

import json
import re
from collections.abc import Iterator
from datetime import datetime, timedelta, timezone
from typing import Any, TypeVar

T = TypeVar("T")
Boarding = dict[str, str | int]
_EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)
_MODES = {"bus": "bus", "tram": "tram", "subway": "metro", "rail": "rail", "ferry": "ferry"}
_DIGITRANSIT_MODES = {key.upper(): value for key, value in _MODES.items()}
_IDS = ("route_id", "trip_id", "from_id", "to_id")
_SCHEDULED_TIME = re.compile(
    r"([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2})"
    r"(?:(:[0-9]{2})(?:\.0{1,9})?)?(Z|[+-][0-9]{2}:[0-5][0-9])"
)


def decode_json(raw: bytes | str) -> dict[str, Any]:
    """Decode a planner response or coverage object without losing duplicate keys."""

    def unique(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        fields = dict(pairs)
        if len(fields) != len(pairs):
            raise ValueError("duplicate JSON object key")
        return fields

    data = json.loads(raw, object_pairs_hook=unique)
    if not isinstance(data, dict):
        raise ValueError("expected a JSON object")
    return data


def _field(data: object, path: str, kind: type[T]) -> T:
    for key in path.split("."):
        data = data.get(key) if isinstance(data, dict) else None
    if type(data) is not kind or (isinstance(data, str) and not data.strip()):
        raise ValueError(f"{path} requires a {kind.__name__} value")
    return data


def _identifier(value: object, name: str) -> str:
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z][A-Za-z0-9._:-]{0,127}", value):
        raise ValueError(f"{name} must be a FareEvent identifier")
    return value


def _uint32(leg: dict[str, Any], key: str) -> int:
    value = _field(leg, key, int)
    if not 0 <= value < 2**32:
        raise ValueError(f"{key} must be an unsigned 32-bit integer")
    return value


def _at(origin: int, leg: dict[str, Any], key: str) -> datetime:
    return _EPOCH + timedelta(seconds=origin + _uint32(leg, key))


def _scheduled(leg: dict[str, Any], key: str) -> datetime:
    match = _SCHEDULED_TIME.fullmatch(_field(leg, f"{key}.scheduledTime", str))
    if not match:
        raise ValueError(f"{key}.scheduledTime requires ISO time with an offset and whole seconds")
    # Normalize JavaScript's .000Z spelling without truncating subsecond instants.
    minute, seconds, offset = match.groups("")
    stamp = minute + seconds + offset.replace("Z", "+00:00")
    return datetime.fromisoformat(stamp).astimezone(timezone.utc)


def _legs(
    itinerary: object, origin: int | None = None
) -> Iterator[tuple[dict[str, Any], datetime, datetime]]:
    previous = None
    for leg in _field(itinerary, "legs", list):
        if origin is None:
            start, end = _scheduled(leg, "start"), _scheduled(leg, "end")
        else:
            start, end = _at(origin, leg, "departure_s"), _at(origin, leg, "arrival_s")
        if end < start or (previous is not None and start < previous):
            raise ValueError("itinerary legs overlap or run backwards")
        previous = end
        yield leg, start, end


def _utc(instant: datetime) -> str:
    return instant.isoformat().replace("+00:00", "Z")


def _boarding(
    start: datetime, end: datetime, mode: str | None, ids: Boarding
) -> Boarding:
    if mode is None:
        raise ValueError("unsupported transit mode")
    return {**ids, "mode": mode, "occurred_at": _utc(start), "alighted_at": _utc(end)}


def _netweevil(
    response: dict[str, Any], index: int, feed_id: str | None
) -> list[Boarding]:
    service: dict[str, Any] = {}
    result = response
    if "result" in response:
        service = _field(response, "service", dict)
        actual = _field(service, "feed_id", str)
        if feed_id is not None and feed_id != actual:
            raise ValueError("feed_id does not match NetWeevil service.feed_id")
        if service.get("feed_ids"):
            raise ValueError("expected a single NetWeevil feed")
        feed_id = actual
        result = _field(response, "result", dict)
    elif not isinstance(feed_id, str) or not feed_id.strip():
        raise ValueError("raw NetWeevil results require feed_id (--feed-id)")
    if feed_id.startswith("catalog:"):
        raise ValueError("use the stored NetWeevil feed_id for a catalog selection")
    if result.get("outcome") != "scheduled":
        raise ValueError("expected a scheduled NetWeevil result")
    if result.get("feeds") or result.get("realtime") is not None:
        raise ValueError("use a single NetWeevil feed without realtime")
    if "edits" in service or "edits" in result:
        raise ValueError("NetWeevil timetable edits can change the zones traversed")
    origin = _field(result, "time_context.time_origin_unix_s", int)
    if "time_origin_unix_s" in service and _field(service, "time_origin_unix_s", int) != origin:
        raise ValueError("NetWeevil service and result disagree on time_origin_unix_s")
    if index:
        alternatives = _field(result, "alternatives", list)
        if index > len(alternatives):
            raise ValueError("NetWeevil alternative out of range")
        result = alternatives[index - 1]
        if _field(result, "alternative_index", int) != index:
            raise ValueError("unexpected NetWeevil alternative_index")

    rides = []
    for leg, start, end in _legs(result, origin):
        kind = _field(leg, "leg_type", str)
        if any(leg.get(k) is not None for k in ("feed_id", "from_feed_id", "to_feed_id", "realtime")):
            raise ValueError("expected a scheduled single-feed NetWeevil leg")
        if kind in ("access", "transfer", "egress", "indoor"):
            if leg.get("street_mode", "walk") != "walk" or leg.get("mode") is not None:
                raise ValueError("only walking connections are supported")
            continue
        if kind != "transit":
            raise ValueError("unsupported NetWeevil leg_type")
        ids: Boarding = {key: _field(leg, key, str) for key in _IDS}
        ids["feed_id"] = feed_id
        ids["run_index"] = _uint32(leg, "run_index")
        rides.append(_boarding(start, end, _MODES.get(_field(leg, "mode", str)), ids))
    if _field(result, "summary.boarding_count", int) != len(rides):
        raise ValueError("NetWeevil boarding_count does not match the transit legs")
    return rides


def _check_trip(leg: dict[str, Any], for_quote: bool) -> None:
    for key in ("pickupType", "dropoffType"):
        if leg.get(key) not in (None, "SCHEDULED"):
            raise ValueError(f"unsupported Digitransit {key} for regular scheduled travel")

    state = _field(leg, "tripOnServiceDate.realTimeTripState", dict)
    for key in ("canceled", "added", "tripPatternModified"):
        if (for_quote or key == "canceled" or key in state) and _field(state, key, bool):
            raise ValueError(f"unsupported Digitransit trip status {key}")

    # OTP includes both endpoints in stopCalls. A single call can be skipped
    # without canceling the whole trip. Null realTime means no live information.
    if not for_quote and "stopCalls" not in leg:
        return
    calls = _field(leg, "stopCalls", list)
    if len(calls) < 2:
        raise ValueError("stopCalls requires boarding and alighting calls")
    for call in (calls[0], calls[-1]):
        if not isinstance(call, dict) or (for_quote and "realTime" not in call):
            raise ValueError("stopCalls requires realTime with cancellation status")
        if call.get("realTime") is not None and _field(call, "realTime.canceled", bool):
            raise ValueError("canceled Digitransit boarding or alighting call")


def _digitransit(
    response: dict[str, Any], index: int, for_quote: bool
) -> list[Boarding]:
    if response.get("errors"):
        raise ValueError("Digitransit response contains GraphQL errors")
    plan = _field(response, "data.planConnection", dict)
    if _field(plan, "routingErrors", list):
        raise ValueError("Digitransit response contains routing errors")
    edges = _field(plan, "edges", list)
    if index >= len(edges):
        raise ValueError("Digitransit itinerary out of range")
    rides = []
    for leg, start, end in _legs(_field(edges[index], "node", dict)):
        mode = _field(leg, "mode", str)
        if not _field(leg, "transitLeg", bool):
            if mode != "WALK":
                raise ValueError("only walking connections are supported")
            continue
        if _field(leg, "interlineWithPreviousLeg", bool):
            raise ValueError("interlined transit legs require explicit boarding semantics")
        _check_trip(leg, for_quote)
        ids: Boarding = {
            "route_id": _field(leg, "route.gtfsId", str),
            "trip_id": _field(leg, "trip.gtfsId", str),
            "from_id": _field(leg, "from.stop.gtfsId", str),
            "to_id": _field(leg, "to.stop.gtfsId", str),
        }
        rides.append(_boarding(start, end, _DIGITRANSIT_MODES.get(mode), ids))
    return rides


def _boardings(
    provider: str, response: dict[str, Any], itinerary: int, feed_id: str | None, *, for_quote: bool
) -> list[Boarding]:
    if type(itinerary) is not int or itinerary < 0:
        raise ValueError("itinerary must be a nonnegative integer")
    if not isinstance(response, dict):
        raise ValueError("expected a JSON response object")
    try:
        if provider == "netweevil":
            rides = _netweevil(response, itinerary, feed_id)
        elif provider == "digitransit":
            if feed_id is not None:
                raise ValueError("feed_id applies only to NetWeevil")
            rides = _digitransit(response, itinerary, for_quote)
        else:
            raise ValueError("expected netweevil or digitransit")
    except OverflowError as error:
        raise ValueError("itinerary timestamp out of range") from error
    if not rides:
        raise ValueError("no transit boardings in this itinerary")
    return rides


def boardings(
    provider: str, response: dict[str, Any], *, itinerary: int = 0, feed_id: str | None = None
) -> list[Boarding]:
    """Return one row per boarding for the caller's authoritative zone lookup."""
    return _boardings(provider, response, itinerary, feed_id, for_quote=False)


def quote_events(
    provider: str,
    response: dict[str, Any],
    coverage: dict[str, Any],
    *,
    itinerary: int = 0,
    feed_id: str | None = None,
) -> list[dict[str, Any]]:
    """Match complete coverage to one itinerary and return synthetic FareEvent v1 objects."""
    rides = _boardings(provider, response, itinerary, feed_id, for_quote=True)
    rows = _field(coverage, "legs", list)
    if len(rows) != len(rides):
        raise ValueError("coverage requires one row per transit boarding")
    account = _identifier(coverage.get("account_ref"), "account_ref")
    quote = _identifier(coverage.get("quote_id"), "quote_id")
    source = f"quote:{provider}:{quote}:{itinerary}"
    events = []
    for seq, (ride, row) in enumerate(zip(rides, rows), 1):
        if not isinstance(row, dict):
            raise ValueError(f"coverage row {seq} must be an object")
        for key, value in ride.items():
            if type(row.get(key)) is not type(value) or row[key] != value:
                raise ValueError(f"coverage does not match boarding {seq} field {key}")
        zones = [_identifier(z, "zone") for z in _field(row, "zone_refs", list)]
        if not zones or len(set(zones)) != len(zones):
            raise ValueError(f"boarding {seq} requires nonempty, unique zone_refs")
        events.append({
            "schema_version": "1",
            "event_id": _identifier(f"{source}:{seq}", "generated event_id"),
            "account_ref": account,
            "event_type": "validate",
            "occurred_at": ride["occurred_at"],
            "source": {"source_id": source, "source_sequence": seq},
            "event_data": {"kind": "validate"},
            "service": {
                "mode": ride["mode"],
                "operator_ref": _identifier(row.get("operator_ref"), "operator_ref"),
                "route_ref": _identifier(f"route:{ride['route_id']}", "route_ref"),
                "origin_stop_ref": _identifier(f"stop:{ride['from_id']}", "origin_stop_ref"),
                "destination_stop_ref": _identifier(f"stop:{ride['to_id']}", "destination stop"),
                "zone_refs": sorted(zones),
            },
        })
    return events
