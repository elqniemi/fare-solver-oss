"""EDGE-01 durability, confidentiality and retry behavior with synthetic bytes."""

import json
import multiprocessing
import os
import sqlite3
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
from threading import Barrier
from time import sleep, time_ns
from typing import Any
from unittest.mock import patch

from tools.edge.edge_queue import (
    MAX_DECISION_BYTES,
    MAX_REQUEST_BYTES,
    DecisionMismatch,
    LeaseLost,
    OfflineQueue,
    QueueCorrupt,
    QueueFull,
    RequestConflict,
    _enable_wal,
)

DECISION = b'{"decision_id":"decision_test_private","finality":"provisional"}'


def request(request_id: str = "req-1") -> bytes:
    return json.dumps({
        "request_id": request_id,
        "compiled_ir_digest": "sha256:" + "a" * 64,
        "evaluation_time": "2026-03-10T10:00:00Z",
        "events": [{"account_ref": "acct_test_private"}],
    }, separators=(",", ":")).encode()


def solve(_: bytes) -> bytes:
    return DECISION


def unexpected(_: bytes) -> bytes:
    raise AssertionError("unexpected solve or send")


def crash_before_ack(path: Path, key: bytes) -> None:
    worker = OfflineQueue(path, key, lease_seconds=3600)
    worker.submit(request(), solve)

    def send(data: bytes) -> bytes:
        os._exit(42 if data == request() else 43)

    worker.replay_one(send)


class OfflineTests(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "spool.db"
        self.key = os.urandom(32)
        self.queue = OfflineQueue(self.path, self.key, capacity=3)

    def test_concurrent_first_open_retries_the_wal_upgrade(self) -> None:
        path = self.path.with_name("cold.db")
        with (
            closing(sqlite3.connect(path)) as first,
            closing(sqlite3.connect(path, timeout=0)) as second,
        ):
            first.execute("BEGIN IMMEDIATE")
            with patch("tools.edge.edge_queue.sleep", side_effect=lambda _: first.rollback()):
                _enable_wal(second)
            self.assertEqual(second.execute("PRAGMA journal_mode").fetchone()[0], "wal")

    def test_simultaneous_first_opens_share_one_queue(self) -> None:
        path = self.path.with_name("new ?#1.db")
        start = Barrier(4, timeout=10)

        def first_open(i: int) -> bytes:
            start.wait()
            return OfflineQueue(path, self.key).submit(request(str(i)), solve)

        with ThreadPoolExecutor(max_workers=4) as pool:
            self.assertEqual(list(pool.map(first_open, range(4))), [DECISION] * 4)
        self.assertEqual(OfflineQueue(path, self.key, create=False).pending_count(), 4)

    def test_recovery_never_creates_a_missing_or_empty_queue(self) -> None:
        self.path.rename(self.path.with_suffix(".backup"))
        with self.assertRaises(sqlite3.OperationalError):
            OfflineQueue(self.path, self.key, create=False)
        with self.assertRaises(sqlite3.OperationalError):
            self.queue.submit(request(), unexpected)
        self.assertFalse(self.path.exists())
        self.path.touch()
        with self.assertRaises(QueueCorrupt):
            OfflineQueue(self.path, self.key, create=False)
        self.assertEqual(self.path.read_bytes(), b"")

    def test_open_never_repairs_or_rekeys_a_damaged_or_unrelated_database(self) -> None:
        self.queue.submit(request(), solve)
        original = self.path.read_bytes()
        for i, sql in enumerate((
            "CREATE TABLE unrelated (id INTEGER PRIMARY KEY)",
            "DROP TABLE requests",
            "DROP TABLE deliveries",
            "DROP TABLE queue_key",
            "ALTER TABLE deliveries RENAME TO old; "
            "CREATE TABLE deliveries AS SELECT * FROM old; DROP TABLE old",
            "DELETE FROM queue_key",
            "INSERT INTO queue_key SELECT proof FROM queue_key",
            "UPDATE queue_key SET proof=X'00'",
            "DELETE FROM deliveries",
            "DELETE FROM requests",
            "UPDATE deliveries SET request_id='other'",
            "UPDATE deliveries SET turn=9223372036854775807",
            "UPDATE deliveries SET reconciled=2",
            "UPDATE deliveries SET lease_until='malformed'",
            "UPDATE deliveries SET lease_until='malformed', claim=zeroblob(16)",
            "UPDATE deliveries SET lease_until=0.5, claim=zeroblob(16)",
            "UPDATE deliveries SET lease_until=-1, claim=zeroblob(16)",
            "UPDATE deliveries SET lease_until=1",
            "UPDATE deliveries SET claim=zeroblob(16)",
            "UPDATE deliveries SET lease_until=1, claim=X'01'",
            "UPDATE deliveries SET lease_until=1, claim='0123456789abcdef'",
            "UPDATE deliveries SET reconciled=1, lease_until=1, claim=zeroblob(16)",
        )):
            path = self.path.with_name(f"restore-{i}.db")
            if i:
                path.write_bytes(original)
            with closing(sqlite3.connect(path)) as db, db:
                db.executescript(sql)
            before = path.read_bytes()
            for create in (False, True):
                with self.subTest(sql=sql, create=create):
                    with self.assertRaises(QueueCorrupt):
                        OfflineQueue(path, self.key, create=create)
                    self.assertEqual(path.read_bytes(), before)

    def test_replaced_database_requires_a_new_queue_handle(self) -> None:
        replacement = self.path.with_name("other.db")
        other_key = os.urandom(32)
        OfflineQueue(replacement, other_key)
        replacement.replace(self.path)
        with self.assertRaises(QueueCorrupt):
            self.queue.submit(request(), unexpected)
        self.assertEqual(OfflineQueue(self.path, other_key, create=False).pending_count(), 0)

    def test_restored_schema_cannot_mark_new_requests_as_reconciled(self) -> None:
        with closing(sqlite3.connect(self.path)) as db, db:
            sql = db.execute("SELECT sql FROM sqlite_master WHERE name='deliveries'").fetchone()[0]
            db.execute("DROP TABLE deliveries")
            db.execute(sql.replace("DEFAULT 0", "DEFAULT 1", 1))
        with self.assertRaises(QueueCorrupt):
            OfflineQueue(self.path, self.key, create=False)

    def test_submit_and_reopen_without_network(self) -> None:
        with closing(sqlite3.connect(self.path)) as db:
            self.assertEqual(db.execute("PRAGMA journal_mode").fetchone()[0], "wal")
            # Keep a reader open so the WAL survives the writer's close.
            db.execute("BEGIN")
            db.execute("SELECT count(*) FROM requests").fetchone()
            self.assertEqual(self.queue.submit(request(), solve), DECISION)
            files = b"".join(p.read_bytes() for p in self.path.parent.iterdir())
            self.assertIn(b"req-1", files)
            for value in (b"acct_test_private", b"2026-03-10", b"decision_test_private"):
                self.assertNotIn(value, files)
        reopened = OfflineQueue(self.path, self.key)
        self.assertEqual(reopened.submit(request(), unexpected), DECISION)
        self.assertEqual(reopened.pending_count(), 1)
        with self.assertRaises(RequestConflict):
            reopened.submit(request() + b" ", unexpected)
        self.assertEqual(reopened.replay_one(solve), "req-1")
        self.assertEqual(self.queue.submit(request(), unexpected), DECISION)
        with self.assertRaises(RequestConflict):
            self.queue.submit(request().replace(b"private", b"other"), unexpected)
        self.assertIsNone(self.queue.replay_one(unexpected))

    def test_reject_invalid_or_oversized_input(self) -> None:
        for data in (
            request(""), request("é"), request("a" * 129), request("a\n"), b"{}",
            b'{"request_id":"other",' + request()[1:], b" " * (1 + MAX_REQUEST_BYTES)
        ):
            with self.assertRaises(ValueError):
                self.queue.submit(data, unexpected)
        for decision in (b"", b"x" * (1 + MAX_DECISION_BYTES)):
            with self.assertRaises(ValueError):
                self.queue.submit(request(), lambda _: decision)
        self.assertEqual(self.queue.pending_count(), 0)

    def test_failed_solve_or_second_insert_rolls_back(self) -> None:
        with self.assertRaises(AssertionError):
            self.queue.submit(request(), unexpected)
        with closing(sqlite3.connect(self.path)) as db:
            db.execute("""CREATE TRIGGER reject_delivery BEFORE INSERT ON deliveries
                          BEGIN SELECT RAISE(ABORT, 'test write failure'); END""")
            with self.assertRaises(sqlite3.IntegrityError):
                self.queue.submit(request(), solve)
            db.execute("DROP TRIGGER reject_delivery")
            db.execute("""CREATE TRIGGER skip_delivery BEFORE INSERT ON deliveries
                          BEGIN SELECT RAISE(IGNORE); END""")
            with self.assertRaises(QueueCorrupt):
                self.queue.submit(request(), solve)
            self.assertEqual(db.execute("SELECT count(*) FROM requests").fetchone()[0], 0)
        self.assertEqual(self.queue.pending_count(), 0)

    def test_retention_never_prunes_pending_work(self) -> None:
        for request_id in ("a", "b", "c"):
            self.queue.submit(request(request_id), solve)
        for request_id in ("a", "b"):
            self.assertEqual(self.queue.replay_one(solve), request_id)
        with self.assertRaises(QueueFull):
            self.queue.submit(request("d"), unexpected)
        with self.assertRaises(ValueError):
            self.queue.prune(keep=-1)
        self.assertEqual(self.queue.prune(keep=1), 1)
        self.assertEqual(self.queue.submit(request("b"), unexpected), DECISION)
        self.assertEqual(self.queue.prune(keep=0), 1)
        self.queue.submit(request("d"), solve)
        self.assertEqual(self.queue.replay_one(solve), "c")
        self.assertEqual(self.queue.pending_count(), 1)

    def test_mismatch_and_timeout_retry_the_same_bytes_after_other_work(self) -> None:
        sent = []

        def send(data: bytes) -> bytes:
            sent.append(data)
            if len(sent) == 1:
                return DECISION + b"\n"
            if len(sent) == 3:
                raise TimeoutError
            return DECISION

        self.queue.submit(request("a"), solve)
        self.queue.submit(request("b"), solve)
        with self.assertRaises(DecisionMismatch):
            self.queue.replay_one(send)
        self.assertEqual(self.queue.pending_count(), 2)
        self.assertEqual(self.queue.replay_one(send), "b")
        with self.assertRaises(TimeoutError):
            self.queue.replay_one(send)
        self.assertEqual(self.queue.pending_count(), 1)
        self.assertEqual(OfflineQueue(self.path, self.key).replay_one(send), "a")
        self.assertEqual(sent, [request("a"), request("b"), request("a"), request("a")])

    def test_reject_wrong_key_and_ciphertext_swapped_between_ids(self) -> None:
        self.queue.submit(request("a"), solve)
        self.queue.submit(request("b"), solve)
        with self.assertRaises(QueueCorrupt):
            OfflineQueue(self.path, os.urandom(32))
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("""
                UPDATE requests SET sealed=(SELECT sealed FROM requests WHERE request_id='b')
                WHERE request_id='a'
            """)
        with self.assertRaises(QueueCorrupt):
            self.queue.submit(request("a"), unexpected)
        with self.assertRaises(QueueCorrupt):
            self.queue.replay_one(unexpected)
        self.assertEqual(self.queue.replay_one(solve), "b")
        self.assertEqual(self.queue.pending_count(), 1)

    def test_concurrent_admissions_can_commit_only_one_payload_per_id(self) -> None:
        both_running = Barrier(2, timeout=10)

        def concurrent(data: bytes) -> bytes:
            both_running.wait()
            return solve(data)

        with ThreadPoolExecutor(max_workers=2) as pool:
            for body, suffix, outcome in (
                (request("a"), b"", type(None)),
                (request("b"), b" ", RequestConflict),
            ):
                futures = [
                    pool.submit(self.queue.submit, data, concurrent)
                    for data in (body, body + suffix)
                ]
                exceptions = [type(future.exception()) for future in futures]
                self.assertCountEqual(exceptions, [type(None), outcome])
        self.assertEqual(self.queue.pending_count(), 2)

    def test_device_threads_do_not_exhaust_sqlite_writer_timeout(self) -> None:
        queue = OfflineQueue(self.path, self.key, capacity=8)
        together = Barrier(8, timeout=10)
        connect = sqlite3.connect

        def delayed(*args: Any, **kwargs: Any) -> sqlite3.Connection:
            db: sqlite3.Connection = connect(*args, **kwargs)
            db.execute("PRAGMA busy_timeout=0")
            db.set_trace_callback(
                lambda sql: sleep(0.01) if sql.startswith("INSERT INTO requests") else None
            )
            return db

        def concurrent(data: bytes) -> bytes:
            together.wait()
            return solve(data)

        with closing(connect(self.path)) as anchor, patch("sqlite3.connect", delayed):
            anchor.execute("SELECT count(*) FROM requests").fetchone()
            with ThreadPoolExecutor(max_workers=8) as pool:
                replies = list(pool.map(lambda i: queue.submit(request(str(i)), concurrent), range(8)))
        self.assertEqual(replies, [DECISION] * 8)
        self.assertEqual(queue.pending_count(), 8)

    def test_crash_after_delivery_is_replayable_after_lease_expiry(self) -> None:
        child = multiprocessing.get_context("spawn").Process(
            target=crash_before_ack, args=(self.path, self.key)
        )
        child.start()
        child.join(timeout=15)
        if child.is_alive():
            child.kill()
            child.join()
        self.assertEqual(child.exitcode, 42)
        recovered = OfflineQueue(self.path, self.key, create=False)
        self.assertEqual(recovered.pending_count(), 1)
        self.assertIsNone(recovered.replay_one(unexpected))
        with patch("tools.edge.edge_queue.time_ns", return_value=time_ns() + 3601 * 10**9):
            expired = OfflineQueue(self.path, self.key, create=False)
            self.assertEqual(expired.replay_one(solve), "req-1")
        self.assertEqual(self.queue.pending_count(), 0)

    def test_stale_worker_cannot_acknowledge_replacement(self) -> None:
        other = OfflineQueue(self.path, self.key)
        self.queue.submit(request(), solve)

        def slow_send(_: bytes) -> bytes:
            self.assertIsNone(other.replay_one(unexpected))
            with patch("tools.edge.edge_queue.time_ns", return_value=time_ns() + 60 * 10**9):
                self.assertEqual(other.replay_one(solve), "req-1")
            self.assertEqual(other.prune(keep=0), 1)
            other.submit(request() + b" ", solve)
            return DECISION

        with self.assertRaises(LeaseLost):
            self.queue.replay_one(slow_send)
        self.assertEqual(self.queue.pending_count(), 1)


if __name__ == "__main__":
    unittest.main()
