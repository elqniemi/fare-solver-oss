"""EDGE-01 encrypted spool for exact, at-least-once replay of provisional solves."""

import json
import os
import re
import sqlite3
from collections.abc import Callable, Iterator
from contextlib import closing, contextmanager, nullcontext
from pathlib import Path
from threading import Lock
from time import monotonic, sleep, time_ns

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

MAX_REQUEST_BYTES = 128 * 1024
MAX_DECISION_BYTES = 4 * 1024 * 1024
_CLAIM_BYTES = 16

# Creation and recovery use one schema. A column list alone cannot establish
# uniqueness, the pending default or the cascade required by prune.
_TABLES = (
    "CREATE TABLE queue_key (proof BLOB NOT NULL)",
    """CREATE TABLE requests (
        request_id TEXT PRIMARY KEY NOT NULL,
        sealed BLOB NOT NULL
    )""",
    """CREATE TABLE deliveries (
        turn INTEGER PRIMARY KEY,
        request_id TEXT UNIQUE NOT NULL REFERENCES requests ON DELETE CASCADE,
        reconciled INTEGER NOT NULL DEFAULT 0,
        lease_until INTEGER NOT NULL DEFAULT 0,
        claim BLOB
    )""",
)


class RequestConflict(ValueError):
    """A retained ID already identifies different bytes."""


class QueueFull(RuntimeError):
    """Admission would exceed the retained record limit."""


class QueueCorrupt(RuntimeError):
    """The queue failed a storage or authentication check."""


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


def _pristine(db: sqlite3.Connection) -> bool:
    return db.execute("PRAGMA schema_version").fetchone()[0] == 0 and not db.execute(
        "SELECT 1 FROM sqlite_master LIMIT 1"
    ).fetchone()


class OfflineQueue:
    """Share one local SQLite file and a dedicated 32-byte key across workers."""

    def __init__(
        self, path: str | Path, key: bytes, *, capacity: int = 1000, lease_seconds: int = 30,
        create: bool = True,
    ) -> None:
        if not isinstance(key, bytes) or len(key) != 32:
            raise ValueError("expected a 32-byte key")
        if any(type(n) is not int or n < 1 for n in (capacity, lease_seconds)):
            raise ValueError("capacity and lease_seconds must be positive integers")
        if str(path) in ("", ":memory:"):
            raise ValueError("a durable database path is required")
        self._uri = Path(path).absolute().as_uri()
        self._cipher = AESGCM(key)
        self._capacity = capacity
        self._lease_ns = lease_seconds * 1_000_000_000
        self._writer = Lock()
        self._proof: bytes | None = None
        with self._db(write=True, create=create) as db:
            # Recheck under the write lock in case another opener initialized first.
            if create and _pristine(db):
                for statement in _TABLES:
                    db.execute(statement)
                db.execute("CREATE INDEX delivery_order ON deliveries(reconciled, turn)")
                db.execute("INSERT INTO queue_key VALUES (?)", (self._seal("", b"", b""),))
            schema = db.execute("""
                SELECT sql FROM sqlite_master
                WHERE type IN ('table', 'trigger', 'view') AND name NOT GLOB 'sqlite_*'
            """)
            if sorted(sql.split() for sql, in schema) != sorted(sql.split() for sql in _TABLES):
                raise QueueCorrupt("incompatible queue schema")
            proofs = db.execute("SELECT proof FROM queue_key LIMIT 2").fetchall()
            if len(proofs) != 1 or self._open("", proofs[0][0]) != (b"", b""):
                raise QueueCorrupt("invalid queue key proof")
            self._proof = proofs[0][0]
            # A text deadline never expires. The tail position must also admit turn + 1.
            requests, deliveries, valid_pairs = db.execute("""
                SELECT (SELECT count(*) FROM requests), (SELECT count(*) FROM deliveries),
                       (SELECT count(*) FROM requests JOIN deliveries USING(request_id)
                        WHERE turn > 0 AND typeof(turn + 1)='integer'
                          AND reconciled IN (0, 1) AND typeof(lease_until)='integer'
                          AND ((lease_until=0 AND claim IS NULL)
                            OR (reconciled=0 AND lease_until>0
                                AND typeof(claim)='blob' AND length(claim)=?)))
            """, (_CLAIM_BYTES,)).fetchone()
            if not requests == deliveries == valid_pairs:
                raise QueueCorrupt("inconsistent delivery records")

    @contextmanager
    def _db(self, *, write: bool = False, create: bool = False) -> Iterator[sqlite3.Connection]:
        uri = self._uri + ("?mode=rwc" if create else "?mode=rw")
        with closing(sqlite3.connect(uri, uri=True, isolation_level=None)) as db:
            if create and _pristine(db):
                _enable_wal(db)
            elif db.execute("PRAGMA journal_mode").fetchone()[0] != "wal":
                raise QueueCorrupt("expected a WAL queue")
            db.execute("PRAGMA synchronous=FULL")
            db.execute("PRAGMA foreign_keys=ON")
            # A device has one WAL writer. Queue its threads before SQLite's
            # busy timeout, reserving that budget for other connections.
            with (self._writer if write else nullcontext()), db:
                db.execute("BEGIN IMMEDIATE" if write else "BEGIN")
                # Do not write to a different queue restored at the same path.
                if self._proof is not None and db.execute(
                    "SELECT proof FROM queue_key LIMIT 2"
                ).fetchall() != [(self._proof,)]:
                    raise QueueCorrupt("queue replaced while open")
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
            raise QueueCorrupt(request_id or "invalid queue key proof") from error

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
            saved = db.execute("INSERT INTO requests VALUES (?, ?)", (request_id, sealed))
            pending = db.execute(
                "INSERT INTO deliveries(request_id, reconciled, lease_until, claim) VALUES (?, 0, 0, NULL)",
                (request_id,),
            )
            if saved.rowcount != 1 or pending.rowcount != 1:
                raise QueueCorrupt("incomplete queue admission")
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
            claim = os.urandom(_CLAIM_BYTES)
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
