"""Persist a local boarding quote or replay pending requests through a loopback gateway."""

import argparse
from http.client import HTTPConnection
from pathlib import Path
import sys

import fare_solver as fs

from . import bundle
from .edge_queue import MAX_DECISION_BYTES, MAX_REQUEST_BYTES, OfflineQueue


def post(connection: HTTPConnection, request: bytes) -> bytes:
    """Post exact bytes to a trusted worker. The caller configures transport security."""
    connection.request("POST", "/v1/solve", request, {"Content-Type": "application/json"})
    with connection.getresponse() as response:
        if response.status != 200:
            raise OSError(f"solve rejected with HTTP {response.status}")
        data = response.read(MAX_DECISION_BYTES + 1)
        if len(data) > MAX_DECISION_BYTES:
            raise ValueError("oversized decision")
        return data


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
    replay.add_argument("--port", type=int, default=8080)
    args = parser.parse_args()
    queue = OfflineQueue(args.database, args.key.read_bytes(), capacity=args.capacity)
    if args.action == "submit":
        policy = bundle.load(args.bundle, args.public_key)
        request = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
        decision = queue.submit(request, lambda raw: fs.solve_request(policy, raw))
        sys.stdout.buffer.write(decision)
        return 0
    connection = HTTPConnection("127.0.0.1", args.port, timeout=5)
    try:
        for _ in range(queue.pending_count()):
            if queue.replay_one(lambda raw: post(connection, raw)) is None:
                break
    finally:
        connection.close()
    remaining = queue.pending_count()
    print(f"{remaining} pending")
    return int(remaining > 0)


if __name__ == "__main__":
    raise SystemExit(main())
