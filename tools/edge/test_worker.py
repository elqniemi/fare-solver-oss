"""Signed policy activation, admission and disconnected replay through a real worker."""

import asyncio
from collections.abc import Iterator
from contextlib import closing, contextmanager, redirect_stderr, redirect_stdout
from http.client import HTTPConnection, HTTPResponse
from importlib import import_module
from importlib.util import find_spec
from io import BytesIO, StringIO
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
from time import monotonic
from typing import Any
import unittest
from unittest.mock import Mock, patch

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

import fare_solver as fs
from tools.edge import bundle, client, load, worker
from tools.edge.edge_queue import MAX_DECISION_BYTES, MAX_REQUEST_BYTES, OfflineQueue, QueueCorrupt


class WorkerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.key = Ed25519PrivateKey.generate()
        self.pem = self.key.public_key().public_bytes(Encoding.PEM, PublicFormat.SubjectPublicKeyInfo)
        source = (load.DEFAULT_CASE / "policy.json").read_text(encoding="utf-8")
        self.package = bundle.sign(source, self.key)
        self.policy = bundle.verify(self.package, self.key.public_key())
        body, self.expected = load.load_case(load.DEFAULT_CASE)
        self.request = json.dumps(dict(body, request_id="trip-1")).encode()

    def test_signature_binds_policy_and_native_build(self) -> None:
        with self.assertRaises(InvalidSignature):
            bundle.verify(self.package, Ed25519PrivateKey.generate().public_key())
        with self.assertRaises(InvalidSignature):
            bundle.verify(self.package[:-1] + b"!", self.key.public_key())
        payload = self.package[64:].replace(b'"native_sha256":"', b'"native_sha256":"0')
        with self.assertRaisesRegex(ValueError, "engine"):
            worker.application(self.key.sign(payload) + payload, self.pem)
        with self.assertRaises(InvalidSignature):
            worker.application(self.package[:-1] + b"!", self.pem)

    def test_unsupported_policy_is_rejected_before_publication(self) -> None:
        source = json.loads((load.DEFAULT_CASE / "policy.json").read_bytes())
        source["journey_rules"]["transfers"][0]["discount"]["price"]["amount_minor"] = 100
        with self.assertRaises(fs.Error):
            bundle.sign(json.dumps(source), self.key)

    @unittest.skipUnless(find_spec("jsonschema"), "install the spec test requirements")
    def test_openapi_contract(self) -> None:
        from referencing import Registry
        from referencing.jsonschema import DRAFT202012

        spec = load.ROOT / "spec"
        document = spec / "edge.openapi.json"
        files = (document, spec / "fare-event.schema.json", spec / "decision.schema.json")
        registry: Registry[Any] = Registry().with_contents(
            ((p.as_uri(), json.loads(p.read_bytes())) for p in files),
            default_specification=DRAFT202012,
        )

        def schema(pointer: str) -> Any:
            ref = f"{document.as_uri()}#/paths/{pointer}/content/application~1json/schema"
            return import_module("jsonschema").Draft202012Validator({"$ref": ref}, registry=registry)

        solve = "~1v1~1solve/post"
        app = worker.application(self.package, self.pem)

        def post(raw: bytes, status: int) -> bytes:
            start = Mock()
            (reply,) = app({
                "REQUEST_METHOD": "POST", "PATH_INFO": "/v1/solve",
                "CONTENT_TYPE": "application/json", "CONTENT_LENGTH": str(len(raw)),
                "wsgi.input": BytesIO(raw),
            }, start)
            self.assertEqual(int(start.call_args.args[0][:3]), status)
            schema(f"{solve}/responses/{status}").validate(json.loads(reply))
            return reply

        request = schema(f"{solve}/requestBody")
        health = schema("~1healthz/get/responses/200")
        (ready,) = app({"REQUEST_METHOD": "GET", "PATH_INFO": "/healthz"}, Mock())
        health.validate(json.loads(ready))
        self.assertFalse(health.is_valid({"compiled_ir_digest": "bad"}))
        data = json.loads(self.request)
        request.validate(data)
        self.assertEqual(post(self.request, 200), self.expected)
        first = data["events"][0]
        request.validate(data | {"events": [first] * 128})
        changes: list[dict[str, Any]] = [
            {"extra": True}, {"request_id": "bad:id"}, {"request_id": "a" * 129},
            {"evaluation_time": "2026-06-10T18:00:00"}, {"compiled_ir_digest": "invalid"},
            {"events": []}, {"events": [first] * 129}, {"events": [dict(first, source={})]},
            {"events": [dict(first, rider_slot_refs=["one"])]},
            {"events": [dict(first, event_type="tap_in", event_data={"kind": "tap_in"})]},
        ]
        for change in changes:
            invalid = data | change
            self.assertFalse(request.is_valid(invalid))
            post(json.dumps(invalid).encode(), 409 if "compiled_ir_digest" in change else 422)

        decision = schema(f"{solve}/responses/200")
        self.assertFalse(decision.is_valid(dict(json.loads(self.expected), finality="finalized")))
        self.assertFalse(decision.is_valid({"finality": "provisional", "coverage_status": "covered"}))
        for status in (400, 411, 413, 415, 500):
            schema(f"{solve}/responses/{status}").validate({"code": 15} if status == 500 else {})

    def test_admission_does_not_return_partial_decisions(self) -> None:
        app = worker.application(self.package, self.pem)
        request = json.loads(self.request)
        request["events"][0]["service"]["zone_refs"] = ["outside-network"]
        data = json.dumps(request).encode()
        cases: list[tuple[int, dict[str, str | None]]] = [
            (405, {"REQUEST_METHOD": "GET"}),
            (404, {"PATH_INFO": "/wrong"}),
            (415, {"CONTENT_TYPE": None}),
            (415, {"CONTENT_TYPE": "text/plain"}),
            (415, {"HTTP_CONTENT_ENCODING": "gzip"}),
            (411, {}),
            (411, {"CONTENT_LENGTH": None}),
            (411, {"CONTENT_LENGTH": ""}),
            (413, {"CONTENT_LENGTH": str(MAX_REQUEST_BYTES + 1)}),
            (400, {"CONTENT_LENGTH": "0"}),
            (400, {"CONTENT_LENGTH": str(len(data) + 1)}),
            (400, {"CONTENT_LENGTH": str(len(data)), "HTTP_TRANSFER_ENCODING": "chunked"}),
            (422, {"CONTENT_LENGTH": "10"}),
            (422, {"CONTENT_LENGTH": str(len(data))}),
        ]
        for expected, headers in cases:
            env = {
                "REQUEST_METHOD": "POST", "PATH_INFO": "/v1/solve",
                "CONTENT_TYPE": "application/json", "wsgi.input": BytesIO(data), **headers,
            }
            calls: list[int] = []
            result = app(env, lambda status, _: calls.append(int(status[:3])))
            self.assertEqual(calls, [expected])
            self.assertEqual(json.loads(result[0]), {"code": 9} if expected == 422 else {})

    def test_pinned_boarding_corpus(self) -> None:
        for path in sorted((load.ROOT / "conformance").glob("CF-*/*/case.json")):
            case = path.parent
            ir = (case / "compiled-ir.bin").read_bytes()
            if not ir.startswith(b"FSIR"):
                continue
            with self.subTest(case=case.name):
                policy = fs.Policy.from_ir(ir)
                body, expected = load.load_case(case)
                request = json.dumps(dict(body, request_id="test")).encode()
                if any(event["event_type"] != "validate" for event in body["events"]):
                    with self.assertRaises(fs.Error):
                        fs.solve_request(policy, request)
                else:
                    self.assertEqual(fs.solve_request(policy, request), expected)

    def test_client_rejects_bad_framing_even_if_the_received_bytes_match(self) -> None:
        size = len(self.expected)
        for headers in [
            f"Content-Length: {size + 1}",
            f"Content-Length: {MAX_DECISION_BYTES + 1}",
            f"Content-Length: {size}\r\nContent-Length: {size}",
            "Transfer-Encoding: chunked",
            "Connection: close",
        ]:
            sock = Mock()
            sock.makefile.return_value = BytesIO(
                f"HTTP/1.1 200 OK\r\n{headers}\r\n\r\n".encode() + self.expected
            )
            response = HTTPResponse(sock)
            response.begin()
            connection = Mock(spec=HTTPConnection)
            connection.getresponse.return_value = response
            with self.subTest(headers=headers), self.assertRaises((OSError, ValueError)):
                client.post(connection, self.request)

    def run_client(self, root: Path, *args: str) -> int:
        command = [
            "client", "--database", str(root / "queue.db"), "--key", str(root / "device.key"), *args
        ]
        with patch.object(sys, "argv", command), redirect_stdout(StringIO()):
            return client.main()

    def test_replica_deadline_limits_the_complete_response(self) -> None:
        # A partial response can outlive a per-read timeout. Leave the peer
        # open so only the exchange deadline can interrupt the client.
        for prefix in [b"HTTP/1.1 200", b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na"]:
            local, peer = socket.socketpair()
            with local, peer, closing(HTTPConnection("127.0.0.1")) as connection:
                local.settimeout(3)
                connection.sock = local
                peer.sendall(prefix)
                with patch.object(client, "_ATTEMPT_SECONDS", 0.05):
                    with self.assertRaisesRegex(TimeoutError, "deadline"):
                        client._attempt(connection, self.request)
                self.assertEqual(local.gettimeout(), 3)

    def test_cli_retention(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            key = os.urandom(32)
            (root / "device.key").write_bytes(key)
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                self.run_client(root, "replay")
            self.assertFalse((root / "queue.db").exists())
            (root / "queue.db").touch()
            for command in [("replay",), ("prune", "--keep", "0")]:
                with self.assertRaises(QueueCorrupt):
                    self.run_client(root, *command)
                self.assertEqual((root / "queue.db").stat().st_size, 0)
            queue = OfflineQueue(root / "queue.db", key, capacity=2)
            for trip in (b"trip-1", b"trip-2"):
                queue.submit(self.request.replace(b"trip-1", trip), lambda _: self.expected)
            self.assertEqual(queue.replay_one(lambda _: self.expected), "trip-1")
            self.assertEqual(self.run_client(root, "prune", "--keep", "0"), 0)
            self.assertEqual(queue.pending_count(), 1)
            queue.submit(self.request.replace(b"trip-1", b"trip-3"), lambda _: self.expected)

    def test_restart_and_replay_over_http(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            spool, key = root / "queue.db", os.urandom(32)
            (root / "device.key").write_bytes(key)
            queue = OfflineQueue(spool, key)
            actual = queue.submit(self.request, lambda raw: fs.solve_request(self.policy, raw))
            self.assertEqual(actual, self.expected)
            # Reserve a port without a listener to model a disconnected validator.
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                with self.assertRaises(OSError):
                    self.run_client(root, "replay", "--port", str(sock.getsockname()[1]))
            self.assertEqual(queue.pending_count(), 1)
            other = load.ROOT / "conformance/CF-P01/flat-single/policy.json"
            with (
                self.replica(root, self.package) as active,
                self.replica(root, bundle.sign(other.read_text(encoding="utf-8"), self.key)) as wrong,
                patch.object(client, "_attempt", wraps=client._attempt) as post,
            ):
                with self.assertRaisesRegex(OSError, "409"):
                    self.run_client(root, "replay", "--port", str(wrong))
                self.assertEqual(queue.pending_count(), 1)
                self.assertEqual(self.run_client(root, "replay", "--port", str(wrong), str(active)), 0)
                self.assertEqual([call.args[1] for call in post.call_args_list], [self.request] * 3)
                with socket.socket() as down:
                    down.bind(("127.0.0.1", 0))
                    missing = down.getsockname()[1]
                    for trip in (b"trip-2", b"trip-3"):
                        queue.submit(self.request.replace(b"trip-1", trip), lambda _: self.expected)
                    post.reset_mock()
                    self.assertEqual(self.run_client(root, "replay", "--port", str(missing), str(active)), 0)
                    self.assertEqual([call.args[0].port for call in post.call_args_list], [missing, active, active])
                self.assertEqual(queue.pending_count(), 0)
                cases = [load.DEFAULT_CASE, load.DEFAULT_CASE.parent / "overlapping-zone-transfers"]
                stats = asyncio.run(load.run([active], 128, 32, 15, cases))
                self.assertEqual(stats["verified"], 128)

    @contextmanager
    def replica(self, root: Path, signed: bytes) -> Iterator[int]:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        package, public = root / f"{port}.bundle", root / f"{port}.pem"
        package.write_bytes(signed)
        key = self.key.public_key()
        public.write_bytes(self.pem)
        process = subprocess.Popen([
            sys.executable, "-m", "tools.edge.worker", str(package),
            "--public-key", str(public), "--port", str(port), "--workers", "2",
        ])
        try:
            self.await_ready(process, port, bundle.verify(signed, key).ir_digest)
            yield port
        finally:
            process.terminate()
            process.wait(timeout=20)

    def await_ready(self, process: subprocess.Popen[bytes], port: int, digest: str) -> None:
        deadline = monotonic() + 30
        while monotonic() < deadline and process.poll() is None:
            try:
                with closing(HTTPConnection("127.0.0.1", port, timeout=1)) as connection:
                    connection.request("GET", "/healthz")
                    with connection.getresponse() as response:
                        self.assertEqual(json.load(response)["compiled_ir_digest"], digest)
                        return
            except OSError:
                try:
                    process.wait(timeout=0.1)
                except subprocess.TimeoutExpired:
                    continue
        self.fail("worker failed to start")
