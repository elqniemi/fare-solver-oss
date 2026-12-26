#!/usr/bin/env python3
"""Verify concurrent loopback solves against a hand-authored conformance decision.

    python tools/edge/load.py --ports 8000 8001 --requests 8192 --concurrency 4096

The timed run excludes body encoding and GET /healthz warmup. Latencies cover successful
POSTs through the last response byte. Any failed solve makes the command exit 1.
"""

import argparse
import asyncio
import json
import math
import sys
from collections import Counter
from collections.abc import Sequence
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from scripts import canonical_json

DEFAULT_CASE = ROOT / "conformance/CF-SYS-HSL/ab-day-with-abc-single"


def load_case(case: Path) -> tuple[dict[str, Any], bytes]:
    manifest = canonical_json.load(case / "case.json")
    decision = canonical_json.load(case / "expected-decision.json")
    events = canonical_json.load(case / "events.json")
    if "submission_order" in manifest:
        by_id = {event["event_id"]: event for event in events}
        events = [by_id[key] for key in manifest["submission_order"]]
    return {
        "compiled_ir_digest": decision["compiled_ir_digest"],
        "evaluation_time": manifest["evaluation_at"],
        "events": events,
    }, canonical_json.canonicalize(decision)


def post(template: dict[str, Any], expected: bytes, port: int, index: int) -> tuple[bytes, bytes]:
    # Preserve duplicate submissions, but make the evidence unique to each account.
    # Only event references change in the independently authored decision.
    ids = {e["event_id"]: f"evt_load_{index}_{n}" for n, e in enumerate(template["events"])}
    events = [dict(e, account_ref=f"acct_test_{index}", event_id=ids[e["event_id"]])
              for e in template["events"]]
    reference = json.loads(expected)
    for entries in (reference["plan"], reference["ledger_delta"], reference["explanation"]["nodes"]):
        for entry in entries:
            entry["event_ids"] = [ids[key] for key in entry["event_ids"]]
    request = dict(template, request_id=f"load-{index}", events=events)
    body = json.dumps(request, ensure_ascii=False, separators=(",", ":")).encode()
    message = (
        f"POST /v1/solve HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"
        f"Content-Type: application/json\r\nContent-Length: {len(body)}\r\n\r\n"
    ).encode() + body
    return message, canonical_json.canonicalize(reference)


async def response(reader: asyncio.StreamReader) -> tuple[int, bytes, bool]:
    """Read one bounded, fixed-length response from a trusted local worker."""
    header = await reader.readuntil(b"\r\n\r\n")
    status, *fields = header[:-4].lower().split(b"\r\n")
    version, code, *_ = status.split(b" ", 2)
    if version != b"http/1.1" or len(code) != 3 or not code.isdigit():
        raise ValueError("invalid HTTP/1.1 response")
    length = None
    close = False
    for field in fields:
        name, value = field.split(b":", 1)
        value = value.strip()
        if name == b"transfer-encoding":
            raise ValueError("expected a fixed-length response")
        if name == b"content-length":
            if length is not None or not value.isdigit():
                raise ValueError("ambiguous response length")
            length = int(value)
        if name == b"connection" and value == b"close":
            close = True
    if length is None or length > 4 * 1024 * 1024:
        raise ValueError("missing or excessive response length")
    return int(code), await reader.readexactly(length), close


async def run(
    ports: list[int], requests: int, concurrency: int, timeout: float, cases: Sequence[Path] = (DEFAULT_CASE,)
) -> dict[str, Any]:
    if not ports or len(set(ports)) != len(ports) or any(not 1 <= p <= 65535 for p in ports):
        raise ValueError("supply distinct loopback ports in 1..65535")
    if not 1 <= concurrency <= requests or not math.isfinite(timeout) or timeout <= 0:
        raise ValueError("require 1 <= concurrency <= requests and a positive finite timeout")
    samples = [load_case(case) for case in cases]
    pins = {template["compiled_ir_digest"] for template, _ in samples}
    if len(pins) != 1:
        raise ValueError("load cases must use one compiled policy")
    expected_health = {"compiled_ir_digest": pins.pop()}
    targets = [ports[i % len(ports)] for i in range(max(concurrency, len(ports)))]
    slots = range(len(targets))
    limit = asyncio.Semaphore(concurrency)
    payloads = []
    for i in range(requests):
        # Rotate answers on each connection to detect stale or cross-request replies.
        turn, slot = divmod(i, len(targets))
        template, expected = samples[(turn + slot) % len(samples)]
        payloads.append(post(template, expected, targets[slot], i))
    connections: dict[int, tuple[asyncio.StreamReader, asyncio.StreamWriter]] = {}
    verified_by_port = dict.fromkeys(ports, 0)
    active = peak = 0
    statuses: Counter[int] = Counter()
    errors: Counter[str] = Counter()
    latencies: list[float] = []
    clock = asyncio.get_running_loop().time

    async def connect(slot: int) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
        connections[slot] = await asyncio.open_connection("127.0.0.1", targets[slot], limit=16384)
        return connections[slot]

    async def warm(slot: int) -> None:
        reader, writer = await connect(slot)
        writer.write(f"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1:{targets[slot]}\r\n\r\n".encode())
        await writer.drain()
        status, body, close = await response(reader)
        if status != 200 or close or json.loads(body) != expected_health:
            raise ValueError(f"port {targets[slot]} requires a healthy worker with the requested policy")

    async def send(slot: int, payload: bytes) -> tuple[int, bytes, bool]:
        nonlocal active, peak
        reader, writer = connections[slot]
        if writer.is_closing() or reader.at_eof():
            writer.close()
            reader, writer = await connect(slot)
        writer.write(payload)
        await writer.drain()
        active += 1
        peak = max(peak, active)
        try:
            return await response(reader)
        finally:
            active -= 1

    async def submit(slot: int) -> None:
        for i in range(slot, requests, len(targets)):
            async with limit:
                start = clock()
                try:
                    payload, reference = payloads[i]
                    status, data, close = await asyncio.wait_for(send(slot, payload), timeout)
                    statuses[status] += 1
                    if status == 200:
                        if data == reference:
                            latencies.append(1000 * (clock() - start))
                            verified_by_port[targets[slot]] += 1
                        else:
                            errors["mismatches"] += 1
                    if not close:
                        continue
                except asyncio.TimeoutError:
                    errors["timeouts"] += 1
                except (OSError, EOFError, ValueError, asyncio.LimitOverrunError):
                    errors["transport_errors"] += 1
                # A late response cannot be allowed to satisfy a different request.
                connections[slot][1].close()

    try:
        warmups = asyncio.gather(*(warm(i) for i in slots), return_exceptions=True)
        for error in await asyncio.wait_for(warmups, timeout):
            if error is not None:
                raise error
        start = clock()
        await asyncio.gather(*(submit(i) for i in slots))
        elapsed = clock() - start
    finally:
        for _, writer in connections.values():
            writer.close()

    latencies.sort()
    verified = len(latencies)
    return {
        "cases": [case.name for case in cases],
        "verified_by_port": verified_by_port,
        "concurrency": concurrency,
        "peak_in_flight": peak,
        "requests": requests,
        "verified": verified,
        "failures": requests - verified,
        "overloads": statuses[503],
        "timeouts": errors["timeouts"],
        "transport_errors": errors["transport_errors"],
        "mismatches": errors["mismatches"],
        "http_statuses": dict(statuses),
        "seconds": round(elapsed, 6),
        "requests_per_second": round(requests / elapsed, 2),
        "verified_per_second": round(verified / elapsed, 2),
        "latency_ms": {
            f"p{p}": round(latencies[math.ceil(verified * p / 100) - 1], 3) if verified else None
            for p in (50, 95, 99)
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--ports", nargs="+", required=True, type=int, help="127.0.0.1 worker ports")
    parser.add_argument("--requests", type=int, default=8192)
    parser.add_argument("--concurrency", type=int, default=4096)
    parser.add_argument("--timeout", type=float, default=30, help="seconds per HTTP request")
    parser.add_argument(
        "--case", dest="cases", nargs="+", type=Path, default=(DEFAULT_CASE,),
        help="conformance case directories sharing a policy",
    )
    try:
        result = asyncio.run(run(**vars(parser.parse_args())))
    except (
        ValueError, KeyError, OSError, EOFError, asyncio.TimeoutError, asyncio.LimitOverrunError
    ) as error:
        parser.error(f"{type(error).__name__} during setup: {error}")
    print(json.dumps(result, indent=2))
    return int(result["failures"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
