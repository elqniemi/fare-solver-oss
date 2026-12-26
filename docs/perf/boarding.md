# Boarding performance and operating limits

Measured on Linux x86-64 on a shared AMD EPYC 9V74 VM with a four-CPU quota,
16 GiB memory, a 16,384 file descriptor limit, Rust 1.83 and CPython 3.12.14.
The engine and wheel were built in release mode. Host scheduling affected these
numbers. Recheck on the intended validator hardware and gateway before setting
an admission limit or a latency objective.

## Rust engine

The [M1 benchmark](../../crates/engine/benches/m1.rs) uses the same workload on
`9153f96` and this branch. Run `cargo bench --locked -p fare-solver-engine --bench m1`.
To test the baseline, copy the benchmark file and its `[[bench]]` registration
into a clean checkout of that commit. There are no new benchmark dependencies.
The measurements alternate baseline and branch on the same core (`taskset -c 1`).
Each value is the median of seven runs. Each run takes the median of seven batches
after warmup and calibration to approximately 40 ms or longer.

| Workload | Baseline µs | Branch µs | Branch range µs | Speedup |
| --- | ---: | ---: | ---: | ---: |
| HSL-style policy compilation | 5,670 | 48.6 | 40.1–66.3 | 117× |
| Four-boarding solve, compiled policy | 789.4 | 46.7 | 41.1–99.0 | 16.9× |
| Compile and solve together | 5,378 | 121.2 | 102.1–182.6 | 44.4× |
| Flat fare, one boarding | 31.8 | 11.0 | 8.6–13.3 | 2.9× |
| Flat fare, 16 boardings | 381.8 | 86.5 | 73.4–180.2 | 4.4× |
| Flat fare, 128 boardings | 14,288 | 626.1 | 596.6–784.9 | 22.8× |
| Flat fare, 512 boardings | 627,041 | 3,061 | 2,207–3,518 | 205× |
| 14 independent pairs of equal-cost products | 28,504 | 101.7 | 88.0–105.7 | 280× |

Speedups divide the two unrounded medians. Each workload is timed separately.
Scheduling noise was large enough for the baseline combined run to measure
slightly faster than compilation alone. The ranges show the minimum and
maximum run medians on the branch.

The four-boarding case is `CF-SYS-HSL/ab-day-with-abc-single`. The 512-event
stress case uses the library API and is outside the [boarding profile](../../spec/edge.md).
The equal-price case deliberately exercises [independent alternatives](../../spec/m1-components.md).
The largest gains reflect previously repeated work on long histories. Neither case
predicts single-ticket performance. The kernel still fails explicitly when its
exact search runs out of fuel.

## Python bindings

The public API measurements use CPython release wheels with preloaded policies
and events. Each median covers nine paired samples on one core. The first
wheel alternates between samples. Time is thread CPU time per history with
cyclic garbage collection disabled. The benchmark checked the full decision
and total against each fixture before timing.

| History and operation | Baseline µs | Branch µs | Speedup |
| --- | ---: | ---: | ---: |
| One flat boarding, solve and read total | 55.35 | 8.61 | 6.43× |
| One flat boarding, batch of 100 with totals | 66.43 | 10.43 | 6.37× |
| Six HSL-style boardings, solve and read total | 955.65 | 46.83 | 20.41× |
| Six HSL-style boardings, batch of 100 with totals | 963.75 | 56.93 | 16.93× |

Use `CF-P01/flat-single` and `CF-SYS-HSL/adversarial-abc-day-upgrade` with
their specified evaluation instants. Warm each operation once. Time 200 calls
to `fs.solve(policy, events, at=at).total` or two calls to
`[d.total for d in fs.simulate(policy, [events] * 100, at=at)]` per sample.

## Direct worker API

After preparing the policy and schema, seven runs of 8,192 in-memory requests
gave these medians. Each call validates a full JSON request and serializes the
decision. The caller verifies the exact bytes. This excludes startup, disk writes,
signatures and HTTP. Tail latency rose at four threads on this host.

| Threads | Verified/s | p50 µs | p99 µs |
| ---: | ---: | ---: | ---: |
| 1 | 17,090 | 36.4 | 527 |
| 2 | 23,188 | 51.1 | 690 |
| 4 | 29,267 | 57.0 | 1,919 |

Run from the root with the release wheel installed. Each output row gives threads,
verified calls per second, p50 and p99 in microseconds.

```python
from concurrent.futures import ThreadPoolExecutor
from time import perf_counter_ns
import json
import fare_solver as fs
from tools.edge.load import DEFAULT_CASE, load_case

policy = fs.Policy.from_ir((DEFAULT_CASE / "compiled-ir.bin").read_bytes())
policy.prepare_requests()
samples = []
for case in (DEFAULT_CASE, DEFAULT_CASE.parent / "overlapping-zone-transfers"):
    body, expected = load_case(case)
    samples.append((json.dumps(dict(body, request_id="bench")).encode(), expected))

def run(n):
    times = []
    for i in range(n):
        request, expected = samples[i % 2]
        start = perf_counter_ns()
        actual = fs.solve_request(policy, request)
        times.append(perf_counter_ns() - start)
        assert actual == expected
    return times

run(100)
for threads in (1, 2, 4):
    with ThreadPoolExecutor(threads) as pool:
        for _ in range(7):
            start = perf_counter_ns()
            batches = list(pool.map(run, [8192 // threads] * threads))
            elapsed = perf_counter_ns() - start
            times = sorted(t for batch in batches for t in batch)
            print(threads, round(len(times) * 1e9 / elapsed),
                  times[4095] / 1000, times[8110] / 1000)
```

## Loopback HTTP

Follow [the two-replica walkthrough](../../tools/edge/README.md) with the pinned
dependencies. For this matrix set `--capacity 6144` per process for probe headroom.
Vary `--processes` and `--workers` per port. Supply only the ports currently running.
Each configuration alternated these two commands seven times after warmup
across two worker starts, three pairs in one session and four in the next.

```sh
cases="conformance/CF-SYS-HSL/ab-day-with-abc-single conformance/CF-SYS-HSL/overlapping-zone-transfers"
python -m tools.edge.load --ports 18991 18992 --requests 2048 --concurrency 64 --case $cases
python -m tools.edge.load --ports 18991 18992 --requests 8192 --concurrency 4096 --case $cases
```

| Ports × processes × threads | 64 in flight, verified/s | p99 ms | 4,096 in flight, verified/s | p99 ms | 4,096 range, verified/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 × 1 × 1 | 7,990 | 19.1 | 8,204 | 472 | 6,325–9,774 |
| 1 × 1 × 4 | 6,971 | 18.3 | 8,785 | 550 | 4,358–12,235 |
| 1 × 2 × 2 | 14,668 | 10.9 | 7,851 | 537 | 5,695–10,124 |
| 2 × 1 × 2 | 13,831 | 15.2 | 7,534 | 545 | 6,402–10,970 |

The client and all processes ran on the **same host**. Rates and p99 values
are medians of seven runs. The final column shows the slowest and fastest
run at peak concurrency. The client prebuilt the bodies and established HTTP/1.1
connections with policy-pinned readiness probes. Timings start at submission and
include queuing and response reads. Peak concurrency counts POSTs sent and waiting
for responses at the client. A 4,096-request burst queues work behind a small,
bounded number of solver threads.

All 286,720 timed responses matched the reference bytes, including 229,376 at the
higher concurrency. No HTTP failures, timeouts, retries or byte mismatches occurred.
Requests used distinct synthetic accounts and IDs within each run. Each connection
alternated €12.40 and €7.60 cases on the same compiled policy.

For a second workload, sign the policy in `CF-SYS-HSL/offline-two-days` and
start two replicas with one process and two threads each. Run the same pair
of commands with the following cases. These include two service days, a
duplicate submission, out-of-order arrival, cap grants and a transfer across
the cutoff.

```sh
family=conformance/CF-SYS-HSL
cases="$family/offline-two-days $family/cap-before-transfer $family/adversarial-cap-grant"
```

All 71,680 responses matched across seven pairs. At 64 in flight the median
rate was 9,351/s with p99 of 16.2 ms. At 4,096 the median was 6,543/s with
p99 of 685 ms and rates from 4,259 to 8,673/s. Combined, the two workloads
verified 358,400 responses with 286,720 at peak concurrency.

This is a correctness and capacity exercise on loopback. It excludes network
partitions, TLS, a load balancer, settlement and multi-host communication. Additional
processes compete with the client for CPU on this host. A deployment needs a separate
load generator, realistic journey distributions and explicit recovery tests. The
EDGE-01 reference-device latency target remains unverified.

### Fresh connections and losing a replica

Three additional bursts opened 4,096 new TCP connections each for the
€12.40 and €7.60 cases. The client timed each response from the common
start of the burst, including connection setup. It used two healthy replicas,
then sent all work to the remaining replica after stopping the first, then
used two after verifying the replacement. All 12,288 responses matched
without retries. The three p99 times were 2.51 s, 1.68 s and 2.25 s.
This tests routing around a known outage. The [offline exercise](#offline-recovery)
below stops a replica during delivery.

## Maximum boarding count

One additional two-replica run submitted 4,096 requests at once, each with
128 distinct validations in reverse order. All 524,288 validations and their
evidence matched. At 863 verified requests/s the batch took 4.74 s, with
p50 of 2.24 s and p99 of 3.56 s. This single burst tests the event count
limit with flat fares. It uses about 49 KiB of input per request. More
complex policies can be slower or exceed the exact search budget.

For an independent reference, extend [the two-boarding P-01 case](../../conformance/CF-P01/flat-two-boardings)
to one validation every minute from 08:00 through 10:07 UTC on 10 March
2026. Use source sequences 1 through 128 and evaluate at 12:00 UTC. Each
validation buys one single for 300 EUR minor units, so the total is 38,400.
Number the ledger entries and obligations in occurrence order, include all
128 event and entry references in the root proof and set account version
128. Submit the events in reverse sequence. Give each account distinct
event IDs and update the matching references in the expected decision
using the same [load client](../../tools/edge/load.py).

## Offline recovery

The [device queue](../../tools/edge/OFFLINE.md) uses local durable writes. Size it
separately from stateless HTTP. The default retention limit is 1,000 records.
These exercises set the limit to 4,096 and retained the device key across restarts.

- Eight threads submitted one request per synthetic account while disconnected.
  Each result had to match the corresponding €12.40 or €7.60 reference before
  reopening the database. Four replay processes shared a primary and a backup
  gateway. The primary was stopped with 3,695 records pending. Counting replies
  already in transit, the primary returned 403 decisions and the backup 3,693.
  All 4,096 reconciled. SQLite's integrity check passed. Resubmitting every
  retained request returned the same bytes without calling the solver.
- A separate run covered nine HSL-style histories and five signed policies.
  Of 8,198 submissions, 4,096 distinct IDs were admitted. A process exited
  after sending and before acknowledging. The harness also injected 64
  resets, 64 timeouts and 64 mismatched decisions. After lease expiry and
  replay, 4,289 sends yielded 4,096 acknowledgements, no duplicate
  acknowledgements and no pending records. The 28.4 seconds spent admitting
  this workload included retries and durable writes on a shared VM.
- Twelve process exits before or after transaction commits covered queue
  creation, two-row admission, claim, acknowledgement and pruning. With
  a reader holding a snapshot, 160 committed records were recovered from
  the uncheckpointed write-ahead log.

The [queue tests](../../tools/edge/test_edge_queue.py) exercise writer contention,
failure between the two inserts, lease takeover, capacity and damaged restores.
The [worker tests](../../tools/edge/test_worker.py) exercise local HTTP failover,
deadlines, signature checks and exact replay. The large runs above were separate
stress experiments. They assume an intact device key, durable storage and a
trusted policy. They cannot establish whether a disconnected device has all
the account's facts. Settlement requires a replay of the merged history.
