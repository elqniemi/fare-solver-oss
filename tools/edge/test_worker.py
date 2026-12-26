"""Signed policy activation, admission and disconnected replay through a real worker."""

import asyncio
from contextlib import closing
from http.client import HTTPConnection
from io import BytesIO
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
from time import monotonic
import unittest

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

import fare_solver as fs
from tools.edge import bundle, client, load, worker
from tools.edge.edge_queue import MAX_REQUEST_BYTES, OfflineQueue


class WorkerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.key = Ed25519PrivateKey.generate()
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
            bundle.verify(self.key.sign(payload) + payload, self.key.public_key())

    def test_admission_does_not_return_partial_decisions(self) -> None:
        app = worker.application(self.policy.ir)
        for expected, headers in [
            (405, {"REQUEST_METHOD": "GET"}),
            (404, {"PATH_INFO": "/wrong"}),
            (415, {"CONTENT_TYPE": "text/plain"}),
            (415, {"HTTP_CONTENT_ENCODING": "gzip"}),
            (411, {"CONTENT_LENGTH": ""}),
            (413, {"CONTENT_LENGTH": str(MAX_REQUEST_BYTES + 1)}),
            (400, {"CONTENT_LENGTH": str(len(self.request) + 1)}),
            (422, {"CONTENT_LENGTH": "10"}),
        ]:
            env = dict(REQUEST_METHOD="POST", PATH_INFO="/v1/solve", CONTENT_TYPE="application/json")
            env.update(headers)
            calls: list[int] = []
            result = app({**env, "wsgi.input": BytesIO(self.request)},
                         lambda status, _: calls.append(int(status[:3])))
            self.assertEqual(calls, [expected])
            self.assertNotIn("settlement_instruction", json.loads(result[0]))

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

    def test_restart_and_replay_over_http(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            spool, key = root / "queue.db", os.urandom(32)
            queue = OfflineQueue(spool, key)
            actual = queue.submit(self.request, lambda raw: fs.solve_request(self.policy, raw))
            self.assertEqual(actual, self.expected)
            # Reserve a port without a listener to model a disconnected validator.
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
                with closing(HTTPConnection("127.0.0.1", port, timeout=1)) as offline:
                    with self.assertRaises(OSError):
                        queue.replay_one(lambda raw: client.post(offline, raw))
            self.assertEqual(queue.pending_count(), 1)
            package, public = root / "test.bundle", root / "public.pem"
            package.write_bytes(self.package)
            public.write_bytes(self.key.public_key().public_bytes(Encoding.PEM, PublicFormat.SubjectPublicKeyInfo))
            process = subprocess.Popen([
                sys.executable, "-m", "tools.edge.worker", str(package),
                "--public-key", str(public), "--port", str(port), "--workers", "2",
            ])
            try:
                self.await_ready(process, port)
                reopened = OfflineQueue(spool, key)
                with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as online:
                    self.assertEqual(reopened.replay_one(lambda raw: client.post(online, raw)), "trip-1")
                    self.assertEqual(reopened.pending_count(), 0)
                    wrong = self.request.replace(self.policy.ir_digest.encode(), b"wrong")
                    with self.assertRaisesRegex(OSError, "409"):
                        client.post(online, wrong)
                stats = asyncio.run(load.run([port], 128, 32, 15))
                self.assertEqual(stats["verified"], 128)
            finally:
                process.terminate()
                process.wait(timeout=20)

    def await_ready(self, process: subprocess.Popen[bytes], port: int) -> None:
        deadline = monotonic() + 30
        while monotonic() < deadline and process.poll() is None:
            try:
                with closing(HTTPConnection("127.0.0.1", port, timeout=1)) as connection:
                    connection.request("GET", "/healthz")
                    with connection.getresponse() as response:
                        self.assertEqual(json.load(response)["compiled_ir_digest"], self.policy.ir_digest)
                        return
            except OSError:
                try:
                    process.wait(timeout=0.1)
                except subprocess.TimeoutExpired:
                    continue
        self.fail("worker failed to start")
