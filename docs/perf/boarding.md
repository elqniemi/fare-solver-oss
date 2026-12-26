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
Each value is the median of three runs. Each run takes the median of seven batches
after warmup and calibration to approximately 40 ms or longer.

| Workload | Baseline µs | Updated µs | Speedup |
| --- | ---: | ---: | ---: |
| HSL-style policy compilation | 5,739 | 56.0 | 103× |
| Four-boarding solve, compiled policy | 659.8 | 60.2 | 11.0× |
| Compile and solve together | 8,563 | 149.6 | 57.2× |
| Flat fare, one boarding | 30.6 | 11.9 | 2.6× |
| Flat fare, 16 boardings | 410.5 | 97.4 | 4.2× |
| Flat fare, 128 boardings | 13,988 | 632.0 | 22.1× |
| Flat fare, 512 boardings | 615,487 | 2,566 | 240× |
| 14 independent pairs of equal-cost products | 28,768 | 95.2 | 302× |

The four-boarding case is `CF-SYS-HSL/ab-day-with-abc-single`. The 512-event
stress case uses the library API and is outside the [boarding profile](../../spec/edge.md).
The equal-price case deliberately exercises [independent alternatives](../../spec/m1-components.md).
The largest gains reflect previously repeated work on long histories. Neither case
predicts single-ticket performance. The kernel still fails explicitly when its
exact search runs out of fuel.

## Direct worker API

After preparing the policy and schema once, three runs of 8,192 in-memory requests
gave these medians. Each call validates a full JSON request and serializes the
decision. The caller verifies the exact bytes. This excludes startup, disk writes,
signatures and HTTP. Tail latency rose at four threads on this host.

| Threads | Verified/s | p50 µs | p99 µs |
| ---: | ---: | ---: | ---: |
| 1 | 18,718 | 36.3 | 437 |
| 2 | 29,053 | 57.8 | 340 |
| 4 | 26,568 | 57.1 | 2,260 |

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
        for _ in range(3):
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
Each configuration alternated these two commands three times after warmup.

```sh
cases="conformance/CF-SYS-HSL/ab-day-with-abc-single conformance/CF-SYS-HSL/overlapping-zone-transfers"
python -m tools.edge.load --ports 18991 18992 --requests 2048 --concurrency 64 --case $cases
python -m tools.edge.load --ports 18991 18992 --requests 8192 --concurrency 4096 --case $cases
```

| Ports × processes × threads | 64 in flight, verified/s | p99 ms | 4,096 in flight, verified/s | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| 1 × 1 × 1 | 8,387 | 16.0 | 8,019 | 459 |
| 1 × 1 × 4 | 8,612 | 27.9 | 7,326 | 481 |
| 1 × 2 × 2 | 9,134 | 23.5 | 4,780 | 872 |
| 2 × 1 × 2 | 6,978 | 38.9 | 6,904 | 734 |

The client and all processes ran on the **same host**. Each column gives the
median of three runs. The client prebuilt the bodies and established HTTP/1.1
connections with policy-pinned readiness probes. Timings start at submission and
include queuing and response reads. Peak concurrency counts POSTs sent and waiting
for responses at the client. A 4,096-request burst queues work behind a small,
bounded number of solver threads.

All 122,880 timed responses matched the reference bytes, including 98,304 at the
higher concurrency. No HTTP failures, timeouts, retries or byte mismatches occurred.
Requests used distinct synthetic accounts and IDs within each run. Each connection
alternated €12.40 and €7.60 cases on the same compiled policy.

This is a correctness and capacity exercise on loopback. It excludes network
partitions, TLS, a load balancer, settlement and multi-host communication. Additional
processes compete with the client for CPU on this host. A deployment needs a separate
load generator, realistic journey distributions and explicit recovery tests. The
EDGE-01 reference-device latency target remains unverified.
