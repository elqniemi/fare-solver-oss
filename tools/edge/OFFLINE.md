# Offline provisional decisions (EDGE-01)

Run from the repository root with Python 3.10+, the native wheel and the packages in
[`requirements.txt`](requirements.txt) on a device with private local storage. Provision a
dedicated random 32-byte key through the device's secret store and keep it across restarts.
Load the verified, pinned policy before accepting new requests.
Share one queue instance among device threads. It serializes local write
transactions while allowing independent solves, reads and network requests
to overlap. Other processes open their own instance on the same local file.

```python
import fare_solver as fs
from tools.edge.edge_queue import OfflineQueue

queue = OfflineQueue("spool.db", device_key, capacity=1000, lease_seconds=30)
decision = queue.submit(request, lambda data: fs.solve_request(policy, data))

# Run independently when connectivity returns.
existing = OfflineQueue("spool.db", device_key, create=False)
request_id = existing.replay_one(send)
```

`request` is the exact [UTF-8 JSON body](../../spec/edge.md) for `POST /v1/solve`,
at most 128 KiB. It carries `compiled_ir_digest`, `evaluation_time`, `events` and an
opaque `request_id` of 1–128 ASCII
letters, digits, hyphens or underscores. Use a fresh ID per request. Keep the same bytes,
including the original time, for every retry. The trusted local solver validates the body
and returns canonical provisional decision bytes (at most 4 MiB). A successful submission
means both have committed to SQLite in WAL mode with FULL synchronization. An identical
retry returns the stored decision. Different bytes under a retained ID raise `RequestConflict`.

`send(data: bytes) -> bytes` posts the exact bytes to the authenticated solve endpoint with
a timeout shorter than the lease. Raise on transport or HTTP errors. Return the unmodified
decision bytes on success. Each worker claims one request, releasing the write lock before
sending. `replay_one` returns the ID on byte equality or `None` if no work is available.
Failures propagate and move the request behind other pending work. Report `DecisionMismatch`
for investigation and back off between retries. A crash or expired lease can cause duplicate
delivery. The endpoint must support idempotent retries. A superseded worker raises `LeaseLost`
on attempted acknowledgement. Reconciliation never settles a fare.

The CLI allows five seconds for each complete exchange with a local gateway,
including the headers and body. A connection failure, timeout or HTTP 409,
502, 503 or 504 permits one attempt with the same bytes on
the other port. A successful backup becomes the first choice for the rest of that
run. Without a backup the first failure stops replay. A rejected input, malformed
reply or decision mismatch stops replay even with a backup. Only a complete,
fixed-length response with identical decision bytes can reconcile a trip.

```sh
python -m tools.edge.client --database spool.db --key device.key replay --port 8080 8081
```

`pending_count()` includes active leases. Use the same capacity setting on every worker.
All retained rows count toward capacity, including successful replays. On `QueueFull`,
stop admitting new work. When retention rules allow deletion, `prune(keep=n)` keeps the
latest `n` reconciled rows and all pending work. Pruned IDs lose local conflict protection.
To retain 100 reconciled rows, run

```sh
python -m tools.edge.client --database spool.db --key device.key prune --keep 100
```

AES-256-GCM encrypts the request and decision together under a fresh random nonce and
authenticates the ID. Keep travel details out of IDs and logs. IDs, sizes, order and dispatch
state remain visible. Restrict access to the database, WAL and key. Local storage must
guard against deletion or rollback and the device clock must support lease expiry.

Use `create=False` for replay, pruning and any device that expects an existing queue.
The CLI uses it for replay and pruning. With the default `create=True`, submission can
initialize a new queue. Use a dedicated database and preserve its table definitions
in backups. Opening a queue checks those definitions, rejects extra tables, views
or triggers and verifies the key proof and pairing of requests with deliveries.
On `QueueCorrupt` or a SQLite error, stop admission and
preserve the database, WAL and key for recovery. Stop workers before restoring a
consistent backup and reopen the queue before resuming.
