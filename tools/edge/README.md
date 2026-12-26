# Stateless fare workers and offline replay

Use the [boarding API](../../spec/edge.md) for a provisional quote from one complete
account history. The same Rust engine runs inside a worker or on a disconnected device.
Workers need no database or network service to price a request. Each device owns its
own encrypted replay queue. These optional hosts live outside the Python wheel.

## Try a disconnected validator

Run these commands from the repository root on Linux with CPython 3.10+, Rust 1.83
and OpenSSL. Use the same shell for the examples. The signing key and device key
below are disposable demonstration keys.

```sh
python3 -m venv .venv
. .venv/bin/activate
python -m pip install maturin==1.13.3 -r tools/edge/requirements.txt
maturin develop --release --locked --manifest-path bindings/python/Cargo.toml
```

Sign the four-boarding HSL-style example and make a synthetic request. The bundle
command prints the FSIR digest used for routing.

```sh
umask 077
work=$(mktemp -d)
openssl genpkey -algorithm ED25519 -out "$work/sign.pem"
openssl pkey -in "$work/sign.pem" -pubout -out "$work/verify.pem"
openssl rand 32 > "$work/device.key"
python -m tools.edge.bundle conformance/CF-SYS-HSL/ab-day-with-abc-single/policy.json \
  "$work/active.bundle" --key "$work/sign.pem"
python - <<'PY' > "$work/request.json"
import json
from tools.edge.load import DEFAULT_CASE, load_case
body, _ = load_case(DEFAULT_CASE)
print(json.dumps(dict(body, request_id="device-a-trip-1")))
PY
```

No worker needs to be running. The device verifies the bundle and commits the exact
request and decision before returning the quote. The sample total is 1,240 EUR
minor units. Repeating the submission returns the stored bytes.

```sh
device() {
  python -m tools.edge.client --database "$work/device.db" --key "$work/device.key" "$@"
}
device submit "$work/active.bundle" --public-key "$work/verify.pem" \
  < "$work/request.json" > "$work/local.json"
python -c 'import json,sys; print(json.load(sys.stdin)["settlement_instruction"])' < "$work/local.json"
```

Once connected, start a worker and check its readiness. Wait until `GET /healthz`
returns the expected `compiled_ir_digest` before sending traffic.

```sh
serve_fares() {
  exec python -m tools.edge.worker "$work/active.bundle" --public-key "$work/verify.pem" \
    --workers 2 --capacity 4096 --port "$1"
}
serve_fares 18991 &
worker_a=$!
curl --noproxy 127.0.0.1 --retry 10 --retry-connrefused --retry-delay 1 -fsS http://127.0.0.1:18991/healthz
device replay --port 18991
```

Successful replay prints `0 pending`. If a second local gateway is available,
`device replay --port 18991 18992` permits one retry for a connection failure,
socket timeout, policy mismatch or HTTP 502–504. A truncated reply or byte
difference leaves the request pending. Keep the original bundle and engine available
through the retry horizon. See [retention, leases and disaster recovery](OFFLINE.md).
Only prune reconciled records after your idempotency and audit retention period.

## Scale and test

For the second replica, use a second port on this host. Allow enough file descriptors
for all connections plus health probes. Check `ulimit -n` in the worker and test shells.
The load command opens 4,096 loopback connections, warms them and verifies every response
against two independently authored decisions (€12.40 and €7.60), alternating
between them on each connection. Each request uses a distinct synthetic account
and distinct event IDs. The client checks every event reference in the plan,
ledger and explanation to catch stale replies even at the same price.
It does not retry failures.

```sh
serve_fares 18992 &
worker_b=$!
curl --noproxy 127.0.0.1 --retry 10 --retry-connrefused --retry-delay 1 -fsS http://127.0.0.1:18992/healthz
python -m tools.edge.load --ports 18991 18992 --requests 8192 --concurrency 4096 \
  --case conformance/CF-SYS-HSL/ab-day-with-abc-single conformance/CF-SYS-HSL/overlapping-zone-transfers
```

Stop the two background jobs with `kill -TERM "$worker_a" "$worker_b"`. Remove
the disposable keys and database when you no longer need them.

* **Vertical scaling.** Set `--processes` and `--workers` (native solve threads per
  process) to fit CPU quota. Start with one thread per available core in total. The
  solver releases the GIL and shares a prepared policy per process. Granian restarts
  failed worker processes. The parent takes a signed bundle and key snapshot
  before binding. Every child checks that snapshot against its native engine
  before serving. Use immutable deployments and supervise the parent separately.
* **Horizontal scaling.** Run identical replicas behind authenticated TLS gateways.
  Each worker binds loopback and accepts HTTP/1.1. Use a gateway on each host or in
  each pod. Route by the expected policy digest, verify readiness before adding a
  replica, drain old connections on rollout, and reroute immutable requests away from
  failed replicas. No session affinity is needed.
* **Backpressure.** `--capacity` bounds open connections per process including idle
  keep-alives. Reserve space for health checks. Bound the gateway pool, admission
  queue, header and body timeouts, retries and total deadline. Buffer and validate
  bodies up to 128 KiB, use one Content-Length and no transfer or content encoding.
  Shed excess traffic at the gateway with HTTP 503 and Retry-After. Size memory for
  concurrent bodies, responses, solve work and the process count. See the
  [benchmark methodology](../../docs/perf/boarding.md).
* **Identity and privacy.** Keep signing keys on a trusted build host. Provision
  verification keys independently and protect the installed binary and local files.
  Keep travel histories and keys out of logs. Monitor pending age/count, rejected
  policies, response mismatches, queue capacity, disk space, latency and error rates.

## Integration boundary

Send `POST /v1/solve` with `Content-Type: application/json`. Success is the canonical
Decision body. A 409 needs the requested bundle, a 413 exceeds the size limit and a
422 requires checking the numeric error code and inputs. A transient 5xx or transport
failure permits a bounded retry with the exact bytes. Acknowledge only a full, matching
result. A successful response has no payment side effects.

The [NetWeevil and Digitransit examples](../transit/README.md) use a different policy,
`CF-SYS-HSL/ab-transfer`. Sign and serve that policy when trying their requests. Their
inputs are planned trips with explicit zone coverage. Keep them separate from real
validator histories.

An Ed25519 signature covers the domain `fare-solver-edge/v1\n`, compact sorted-key
JSON manifest, newline and raw FSIR. The file is the 64-byte signature followed by
that payload. The manifest binds the installed native extension's SHA-256, engine
version, compiled IR digest, embedded tzdb version and empty M1 epoch list. Sign for
each deployed wheel build and platform. Verification alone cannot detect rollback to
a previously signed bundle. Pin the active digest in trusted deployment configuration.

M1 Decision IDs and artifact placeholders are fixture-compatible. Use the signed build
manifest and immutable request ID for operational correlation. Protect each device's
durable key and local SQLite files, including its WAL. A verified quote depends on a
complete local history, a supported policy and available compute and storage. Hold
unpriced facts at the source if any prerequisite fails. Another device may hold later
or missing facts. Merge and deduplicate those facts under account-level coordination
and recompute before settlement. No edge quote opens a gate, issues a ticket or debits
an account.
