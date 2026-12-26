"""EDGE-01 encrypted spool for exact, at-least-once replay of provisional solves."""

import json
import os
import re
import sqlite3
from collections.abc import Callable, Iterator
from contextlib import closing, contextmanager
from pathlib import Path
from time import monotonic, sleep, time_ns

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

MAX_REQUEST_BYTES = 128 * 1024
MAX_DECISION_BYTES = 4 * 1024 * 1024


class RequestConflict(ValueError):
    """A retained ID already identifies different bytes."""


class QueueFull(RuntimeError):
    """Admission would exceed the retained record limit."""


class QueueCorrupt(RuntimeError):
    """The supplied key could not authenticate stored data."""


class DecisionMismatch(RuntimeError):
    """The remote decision differs from the provisional decision."""


class LeaseLost(RuntimeError):
    """Another worker took over before acknowledgement."""


def _unique_fields(fields: list[tuple[str, object]]) -> dict[str, object]:
    result = dict(fields)
    if len(result) != len(fields):
        raise ValueError("duplicate JSON field")
    return result


def _request_id(data: bytes) -> str:
    if not isinstance(data, bytes) or len(data) > MAX_REQUEST_BYTES:
        raise ValueError("expected request bytes up to 128 KiB")
    body = json.loads(data.decode("utf-8"), object_pairs_hook=_unique_fields)
    if not isinstance(body, dict) or body.keys() != {
        "request_id", "compiled_ir_digest", "evaluation_time", "events"
    }:
        raise ValueError("invalid solve request envelope")
    request_id = body["request_id"]
    if not isinstance(request_id, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,128}", request_id):
        raise ValueError("invalid request_id")
    return request_id


def _enable_wal(db: sqlite3.Connection) -> None:
    # Concurrent first opens can race the journal upgrade and skip SQLite's busy handler.
    deadline = monotonic() + 5
    while True:
        try:
            if db.execute("PRAGMA journal_mode=WAL").fetchone()[0] != "wal":
                raise RuntimeError("SQLite WAL mode is required")
            return
        except sqlite3.OperationalError as error:
            if str(error) != "database is locked" or monotonic() >= deadline:
                raise
            sleep(0.01)


class OfflineQueue:
    """Share one local SQLite file and a dedicated 32-byte key across workers."""

    def __init__(
        self, path: str | Path, key: bytes, *, capacity: int = 1000, lease_seconds: int = 30
    ) -> None:
        if not isinstance(key, bytes) or len(key) != 32:
            raise ValueError("expected a 32-byte key")
        if any(type(n) is not int or n < 1 for n in (capacity, lease_seconds)):
            raise ValueError("capacity and lease_seconds must be positive integers")
        if str(path) in ("", ":memory:"):
            raise ValueError("a durable database path is required")
        self._path = Path(path).absolute()
        self._cipher = AESGCM(key)
        self._capacity = capacity
        self._lease_ns = lease_seconds * 1_000_000_000
        with self._db(write=True, setup=True) as db:
            # An authenticated empty record prevents mixing keys after a restart.
            db.execute("CREATE TABLE IF NOT EXISTS queue_key (proof BLOB NOT NULL)")
            proof = db.execute("SELECT proof FROM queue_key").fetchone()
            if proof is None:
                db.execute("INSERT INTO queue_key VALUES (?)", (self._seal("", b"", b""),))
            else:
                self._open("", proof[0])
            # Claims and retries must never rewrite large encrypted decisions.
            db.execute("""
                CREATE TABLE IF NOT EXISTS requests (
                    request_id TEXT PRIMARY KEY NOT NULL,
                    sealed BLOB NOT NULL
                )
            """)
            db.execute("""
                CREATE TABLE IF NOT EXISTS deliveries (
                    turn INTEGER PRIMARY KEY,
                    request_id TEXT UNIQUE NOT NULL REFERENCES requests ON DELETE CASCADE,
                    reconciled INTEGER NOT NULL DEFAULT 0,
                    lease_until INTEGER NOT NULL DEFAULT 0,
                    claim BLOB
                )
            """)
            db.execute("CREATE INDEX IF NOT EXISTS delivery_order ON deliveries(reconciled, turn)")

    @contextmanager
    def _db(self, *, write: bool = False, setup: bool = False) -> Iterator[sqlite3.Connection]:
        with closing(sqlite3.connect(self._path, isolation_level=None)) as db:
            if setup:
                _enable_wal(db)
            db.execute("PRAGMA synchronous=FULL")
            db.execute("PRAGMA foreign_keys=ON")
            db.execute("BEGIN IMMEDIATE" if write else "BEGIN")
            with db:
                yield db

    def _seal(self, request_id: str, request: bytes, decision: bytes) -> bytes:
        # A literal NUL cannot occur in a UTF-8 JSON request.
        data = request + b"\0" + decision
        nonce = os.urandom(12)
        return nonce + self._cipher.encrypt(nonce, data, request_id.encode())

    def _open(self, request_id: str, sealed: bytes) -> tuple[bytes, bytes]:
        try:
            data = self._cipher.decrypt(sealed[:12], sealed[12:], request_id.encode())
            request, decision = data.split(b"\0", 1)
            return request, decision
        except (InvalidTag, TypeError, ValueError) as error:
            raise QueueCorrupt(request_id) from error

    def _existing(self, db: sqlite3.Connection, request_id: str, data: bytes) -> bytes | None:
        row = db.execute("SELECT sealed FROM requests WHERE request_id=?", (request_id,)).fetchone()
        if row:
            request, decision = self._open(request_id, row[0])
            if request != data:
                raise RequestConflict(request_id)
            return decision
        if db.execute("SELECT count(*) FROM requests").fetchone()[0] >= self._capacity:
            raise QueueFull("retained record limit reached")
        return None

    def submit(self, data: bytes, solve: Callable[[bytes], bytes]) -> bytes:
        """Return a provisional decision only after committing its exact replay record."""
        request_id = _request_id(data)
        with self._db() as db:
            if (existing := self._existing(db, request_id, data)) is not None:
                return existing
        decision = solve(data)
        if not isinstance(decision, bytes) or not 0 < len(decision) <= MAX_DECISION_BYTES:
            raise ValueError("expected nonempty decision bytes up to 4 MiB")
        sealed = self._seal(request_id, data, decision)
        with self._db(write=True) as db:
            # A concurrent admission may have committed while the solver ran.
            if (existing := self._existing(db, request_id, data)) is not None:
                return existing
            db.execute("INSERT INTO requests VALUES (?, ?)", (request_id, sealed))
            db.execute("INSERT INTO deliveries(request_id) VALUES (?)", (request_id,))
        return decision

    def replay_one(self, send: Callable[[bytes], bytes]) -> str | None:
        """Claim a pending request and acknowledge only an exact decision match."""
        with self._db(write=True) as db:
            now = time_ns()
            row = db.execute("""
                SELECT request_id, sealed FROM deliveries JOIN requests USING(request_id)
                WHERE reconciled=0 AND lease_until<=? ORDER BY turn LIMIT 1
            """, (now,)).fetchone()
            if not row:
                return None
            request_id: str = row[0]
            sealed = row[1]
            claim = os.urandom(16)
            db.execute(
                "UPDATE deliveries SET claim=?, lease_until=? WHERE request_id=?",
                (claim, now + self._lease_ns, request_id),
            )

        matched = False
        try:
            request, expected = self._open(request_id, sealed)
            actual = send(request)
            if not isinstance(actual, bytes) or actual != expected:
                raise DecisionMismatch(request_id)
            matched = True
        finally:
            # Move failed attempts to the tail. Only this lease can finish its claim.
            with self._db(write=True) as db:
                changed = db.execute("""
                    UPDATE deliveries SET reconciled=?, lease_until=0, claim=NULL,
                        turn=(SELECT max(turn)+1 FROM deliveries)
                    WHERE request_id=? AND claim=?
                """, (matched, request_id, claim)).rowcount
        if not changed:
            raise LeaseLost(request_id)
        return request_id

    def pending_count(self) -> int:
        """Count outstanding requests, including active leases."""
        with self._db() as db:
            row = db.execute("SELECT count(*) FROM deliveries WHERE reconciled=0").fetchone()
            return int(row[0])

    def prune(self, *, keep: int) -> int:
        """Delete older reconciled records beyond the explicit retention count."""
        if type(keep) is not int or keep < 0:
            raise ValueError("keep must be a nonnegative integer")
        with self._db(write=True) as db:
            return db.execute("""
                DELETE FROM requests WHERE request_id IN (
                    SELECT request_id FROM deliveries
                    WHERE reconciled=1 ORDER BY turn DESC LIMIT -1 OFFSET ?
                )
            """, (keep,)).rowcount
