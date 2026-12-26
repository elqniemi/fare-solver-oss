"""Serve stateless boarding quotes on loopback behind an authenticated gateway."""

import argparse
from collections.abc import Callable
from functools import partial
from http import HTTPStatus
import json
from pathlib import Path
from typing import Any

from granian import Granian
from granian.constants import HTTPModes, Interfaces

import fare_solver as fs

from . import bundle
from .edge_queue import MAX_REQUEST_BYTES

StartResponse = Callable[[str, list[tuple[str, str]]], object]
Application = Callable[[dict[str, Any], StartResponse], list[bytes]]


def application(package: bytes, public_key: bytes) -> Application:
    """Verify on every worker start and share the prepared policy across its threads."""
    policy = bundle.verify_pem(package, public_key)
    health = json.dumps({"compiled_ir_digest": policy.ir_digest}).encode()

    def handle(env: dict[str, Any], start: StartResponse) -> list[bytes]:
        def respond(code: int, data: bytes = b"{}") -> list[bytes]:
            start(f"{code} {HTTPStatus(code).phrase}", [
                ("Content-Type", "application/json"),
                ("Content-Length", str(len(data))),
                ("Cache-Control", "no-store"),
            ])
            return [data]

        if env["REQUEST_METHOD"] == "GET" and env["PATH_INFO"] == "/healthz":
            return respond(200, health)
        if env["PATH_INFO"] != "/v1/solve":
            return respond(404)
        if env["REQUEST_METHOD"] != "POST":
            return respond(405)
        media = env.get("CONTENT_TYPE")
        if (
            not isinstance(media, str)
            or media.partition(";")[0].strip().lower() != "application/json"
            or "HTTP_CONTENT_ENCODING" in env
        ):
            return respond(415)
        length = env.get("CONTENT_LENGTH")
        if not isinstance(length, str) or len(length) > 10 or not length.isdecimal():
            return respond(411)
        size = int(length)
        if not size or "HTTP_TRANSFER_ENCODING" in env:
            return respond(400)
        if size > MAX_REQUEST_BYTES:
            return respond(413)
        body = env["wsgi.input"].read(size)
        if not body or len(body) != size:
            return respond(400)
        try:
            return respond(200, fs.solve_request(policy, body))
        except fs.Error as error:
            status = {6: 409, 15: 500}.get(error.code, 422)
            return respond(status, json.dumps({"code": error.code}).encode())

    return handle


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--public-key", type=Path, required=True)
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--processes", type=int, default=1)
    parser.add_argument("--workers", type=int, default=4, help="native solve threads per process")
    parser.add_argument(
        "--capacity", type=int, default=4096,
        help="open connections per process, including keep-alives and health checks",
    )
    args = parser.parse_args()
    if args.processes < 1 or not 1 <= args.workers <= args.capacity or not 1 <= args.port <= 65535:
        parser.error("require a valid port, positive process count and 1 <= workers <= capacity")
    # Preflight before binding. Reuse these exact files even after a worker crash.
    package, public_key = args.bundle.read_bytes(), args.public_key.read_bytes()
    bundle.verify_pem(package, public_key)
    server = Granian(
        "tools.edge.worker:application", address="127.0.0.1", port=args.port,
        interface=Interfaces.WSGI, http=HTTPModes.http1, websockets=False,
        workers=args.processes, blocking_threads=args.workers, backpressure=args.capacity,
        backlog=max(128, args.capacity), respawn_failed_workers=True, log_access=False,
    )
    server.serve(target_loader=partial(application, package, public_key), wrap_loader=False)


if __name__ == "__main__":
    main()
