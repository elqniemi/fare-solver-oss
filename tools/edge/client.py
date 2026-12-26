"""Persist, replay and prune local boarding quotes."""

import argparse
from contextlib import ExitStack, suppress
from http.client import HTTPConnection
from pathlib import Path
from socket import SHUT_RDWR
import sys
from threading import Timer
from time import monotonic

import fare_solver as fs

from . import bundle
from .edge_queue import MAX_DECISION_BYTES, MAX_REQUEST_BYTES, OfflineQueue

_ATTEMPT_SECONDS = 5.0


def post(connection: HTTPConnection, request: bytes) -> bytes:
    """Post exact bytes to a trusted worker. The caller configures transport security."""
    connection.request("POST", "/v1/solve", request, {"Content-Type": "application/json"})
    with connection.getresponse() as response:
        if response.status in (409, 502, 503, 504):
            raise ConnectionError(f"replica unavailable with HTTP {response.status}")
        if response.status != 200:
            raise OSError(f"solve rejected with HTTP {response.status}")
        # getheader joins duplicate values with a comma. Only one length is valid.
        length = response.getheader("Content-Length") or ""
        if "Transfer-Encoding" in response.headers or len(length) > 10 or not length.isdecimal():
            raise OSError("expected a single fixed-length decision")
        size = int(length)
        if not 0 < size <= MAX_DECISION_BYTES:
            raise ValueError("invalid decision size")
        data = response.read(size)
        if len(data) != size:
            raise OSError("truncated decision")
        return data


def _attempt(connection: HTTPConnection, request: bytes) -> bytes:
    # Socket timeouts restart on every read. Bound the whole exchange so a
    # trickling header or body cannot consume the lease before failover.
    deadline = monotonic() + _ATTEMPT_SECONDS
    if connection.sock is None:
        connection.connect()
    sock = connection.sock
    if sock is None:
        raise ConnectionError("replica unavailable")

    def interrupt() -> None:
        with suppress(OSError):
            sock.shutdown(SHUT_RDWR)

    timer = Timer(deadline - monotonic(), interrupt)
    timer.start()
    try:
        return post(connection, request)
    finally:
        timer.cancel()
        timer.join()
        if monotonic() >= deadline:
            raise TimeoutError("replica deadline exceeded")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--database", type=Path, required=True)
    parser.add_argument("--key", type=Path, required=True, help="private 32-byte device key file")
    parser.add_argument("--capacity", type=int, default=1000)
    actions = parser.add_subparsers(dest="action", required=True)
    submit = actions.add_parser("submit", help="read one immutable request from stdin")
    submit.add_argument("bundle", type=Path)
    submit.add_argument("--public-key", type=Path, required=True)
    replay = actions.add_parser("replay", help="replay pending requests, stopping on failure")
    replay.add_argument("--port", type=int, nargs="+", default=[8080], help="primary and optional backup port")
    prune = actions.add_parser("prune", help="remove older reconciled records")
    prune.add_argument(
        "--keep", type=int, required=True, metavar="N", help="retain the latest N reconciled records"
    )
    args = parser.parse_args()
    if args.action != "submit" and not args.database.is_file():
        parser.error("replay and prune require an existing queue database")
    if args.action == "replay" and (
        len(args.port) > 2 or len(set(args.port)) != len(args.port)
        or any(not 1 <= port <= 65535 for port in args.port)
    ):
        parser.error("supply one or two distinct ports in 1..65535")
    if args.action == "prune" and args.keep < 0:
        parser.error("keep must be nonnegative")
    queue = OfflineQueue(
        args.database, args.key.read_bytes(), capacity=args.capacity, create=args.action == "submit"
    )
    if args.action == "submit":
        policy = bundle.load(args.bundle, args.public_key)
        request = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
        decision = queue.submit(request, lambda raw: fs.solve_request(policy, raw))
        sys.stdout.buffer.write(decision)
        return 0
    if args.action == "prune":
        print(f"{queue.prune(keep=args.keep)} reconciled records removed")
        return 0
    with ExitStack() as stack:
        replicas = [HTTPConnection("127.0.0.1", port, timeout=_ATTEMPT_SECONDS) for port in args.port]
        for connection in replicas:
            stack.callback(connection.close)

        def send(raw: bytes) -> bytes:
            try:
                return _attempt(replicas[0], raw)
            except (ConnectionError, TimeoutError):
                if len(replicas) == 1:
                    raise
                replicas.reverse()
                replicas[1].close()
                return _attempt(replicas[0], raw)

        for _ in range(queue.pending_count()):
            if queue.replay_one(send) is None:
                break
    remaining = queue.pending_count()
    print(f"{remaining} pending")
    return int(remaining > 0)


if __name__ == "__main__":
    raise SystemExit(main())
