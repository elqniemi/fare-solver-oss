"""Loopback integration checks for the conformance load client."""

import asyncio
import json
import unittest
from collections import Counter
from collections.abc import Awaitable, Callable
from http.client import parse_headers
from io import BytesIO
from typing import Any

from tools.edge import load

EXPECTED = json.loads((load.DEFAULT_CASE / "expected-decision.json").read_bytes())
CANONICAL = json.dumps(EXPECTED, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def matching(request: dict[str, Any]) -> bytes:
    answer = CANONICAL
    for old, event in zip(EXPECTED["explanation"]["nodes"][0]["event_ids"], request["events"]):
        answer = answer.replace(old.encode(), event["event_id"].encode())
    return answer


def reply(status: int = 200, body: bytes = CANONICAL, headers: bytes = b"") -> bytes:
    head = f"HTTP/1.1 {status} Test\r\nContent-Length: {len(body)}\r\n"
    return head.encode() + headers + b"\r\n" + body


class LoadTest(unittest.IsolatedAsyncioTestCase):
    async def replica(self, solve: Callable[[str, dict[str, Any]], Awaitable[bytes]]) -> int:
        async def serve(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
            try:
                while line := await reader.readline():
                    headers = parse_headers(BytesIO(await reader.readuntil(b"\r\n\r\n")))
                    if line == b"GET /healthz HTTP/1.1\r\n":
                        health = {"compiled_ir_digest": EXPECTED["compiled_ir_digest"]}
                        writer.write(reply(body=json.dumps(health).encode()))
                    else:
                        self.assertEqual(line, b"POST /v1/solve HTTP/1.1\r\n")
                        self.assertEqual(headers["Content-Type"], "application/json")
                        data = await reader.readexactly(int(headers["Content-Length"]))
                        writer.write(await solve(headers["Host"], json.loads(data)))
                    await writer.drain()
            finally:
                writer.close()

        server = await asyncio.start_server(serve, "127.0.0.1", 0)
        self.addAsyncCleanup(server.wait_closed)
        self.addCleanup(server.close)
        return int(server.sockets[0].getsockname()[1])

    async def test_parallel_replicas(self) -> None:
        gate = asyncio.Event()
        bodies = []
        targets: Counter[str] = Counter()

        async def solve(host: str, body: dict[str, Any]) -> bytes:
            targets[host] += 1
            bodies.append(body)
            if len(bodies) == 4:
                gate.set()
            await gate.wait()
            return reply(body=matching(body))

        ports = [await self.replica(solve), await self.replica(solve)]
        result = await load.run(ports, requests=8, concurrency=4, timeout=5)
        self.assertEqual(sorted(targets.values()), [4, 4])
        self.assertEqual(result["verified_by_port"], dict.fromkeys(ports, 4))
        self.assertEqual(result["peak_in_flight"], 4)
        self.assertEqual(result["verified"], 8)
        self.assertEqual(result["failures"], 0)
        self.assertGreater(result["verified_per_second"], 0)
        times = result["latency_ms"]
        self.assertLessEqual(times["p50"], times["p95"])
        self.assertLessEqual(times["p95"], times["p99"])
        events = json.loads((load.DEFAULT_CASE / "events.json").read_bytes())
        manifest = json.loads((load.DEFAULT_CASE / "case.json").read_bytes())
        self.assertEqual(len({body["request_id"] for body in bodies}), 8)
        self.assertEqual(len({body["events"][0]["account_ref"] for body in bodies}), 8)
        self.assertEqual(len({e["event_id"] for body in bodies for e in body["events"]}), 8 * len(events))
        for body in bodies:
            self.assertEqual(
                set(body), {"request_id", "compiled_ir_digest", "evaluation_time", "events"}
            )
            self.assertRegex(body["request_id"], r"^[A-Za-z0-9_-]{1,128}$")
            self.assertEqual(body["compiled_ir_digest"], EXPECTED["compiled_ir_digest"])
            self.assertEqual(body["evaluation_time"], manifest["evaluation_at"])
            account = body["events"][0]["account_ref"]
            for event, original in zip(body["events"], events):
                self.assertEqual(event, dict(original, account_ref=account, event_id=event["event_id"]))

    async def test_mixed_fares_reject_stale_responses(self) -> None:
        cached = b""

        async def stale(host: str, body: dict[str, Any]) -> bytes:
            nonlocal cached
            cached = cached or matching(body)
            return reply(body=cached)

        port = await self.replica(stale)
        first = load.DEFAULT_CASE
        result = await load.run([port], 4, 1, 5, [first, first.parent / "overlapping-zone-transfers"])
        # A stale answer fails even when the new account owes the same price.
        self.assertEqual(result["verified"], 1)
        self.assertEqual(result["mismatches"], 3)
        with self.assertRaises(ValueError):
            await load.run([port], 4, 1, 5, [first, first.parent / "ab-single"])

    async def test_counts_errors_without_retry_or_redirect(self) -> None:
        statuses = iter([200, 200, 400, 503, 307])
        seen = 0

        async def solve(host: str, body: dict[str, Any]) -> bytes:
            nonlocal seen
            seen += 1
            return reply(
                next(statuses),
                matching(body) if seen == 1 else matching(body) + b"\n",
                b"Retry-After: 0\r\nLocation: /v1/solve\r\n",
            )

        result = await load.run([await self.replica(solve)], 5, 1, 5)
        self.assertEqual(seen, 5)
        self.assertEqual(result["verified"], 1)
        self.assertEqual(result["failures"], 4)
        self.assertEqual(result["mismatches"], 1)
        self.assertEqual(result["overloads"], 1)
        self.assertEqual(result["http_statuses"], {200: 2, 400: 1, 503: 1, 307: 1})

    async def test_timeout(self) -> None:
        gate = asyncio.Event()

        async def stalled(host: str, body: dict[str, Any]) -> bytes:
            await gate.wait()
            return reply()

        try:
            result = await load.run([await self.replica(stalled)], 1, 1, 0.5)
        finally:
            gate.set()
        self.assertEqual(result["timeouts"], 1)
        self.assertEqual(result["failures"], 1)
        self.assertIsNone(result["latency_ms"]["p99"])

    async def test_reconnects_without_replaying(self) -> None:
        seen = []

        async def solve(host: str, body: dict[str, Any]) -> bytes:
            seen.append(body["request_id"])
            if len(seen) == 1:
                return reply(body=matching(body), headers=b"Connection: close\r\n")
            if len(seen) == 2:
                return b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
            return reply(body=matching(body))

        result = await load.run([await self.replica(solve)], 3, 1, 5)
        self.assertEqual(seen, ["load-0", "load-1", "load-2"])
        self.assertEqual(result["transport_errors"], 1)
        self.assertEqual(result["verified"], 2)

    async def test_refuses_unbounded_or_ambiguous_responses(self) -> None:
        for field in (
            b"Server: test",
            b"Content-Length: -1",
            b"Content-Length: 4194305",
            b"Content-Length: 0\r\nContent-Length: 0",
            b"Transfer-Encoding: chunked\r\nContent-Length: 0",
        ):
            reader = asyncio.StreamReader()
            reader.feed_data(b"HTTP/1.1 200 OK\r\n" + field + b"\r\n\r\n")
            reader.feed_eof()
            with self.assertRaises(ValueError):
                await load.response(reader)

    async def test_invalid_limits(self) -> None:
        for ports in ([], [0], [65536], [8000, 8000]):
            with self.assertRaises(ValueError):
                await load.run(ports, 1, 1, 1)
        with self.assertRaises(ValueError):
            await load.run([8000], 1, 2, 1)
        with self.assertRaises(ValueError):
            await load.run([8000], 1, 1, float("nan"))

    def test_replay_submission_order(self) -> None:
        case = load.ROOT / "conformance/CF-EDGE-REPLAY/identical-duplicate-dedup"
        body, _ = load.load_case(case)
        self.assertEqual(body["events"], json.loads((case / "events.json").read_bytes()) * 2)
