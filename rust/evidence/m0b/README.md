# M0b Linux diagnostics · 17 December 2026

Build commit ab0bbed69e6ff9e2f6247960d3231b5674d9a3a0 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
Remote paint includes clock uncertainty and root-screen sampling at
four-millisecond intervals. Both runs are local diagnostics. Checkpoint B
still requires the reference pairs.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.899857 s | 97.570–102.426 ms | 0.095896 ms | 112.448630 ms |
| [Theo → Mira](theo/report.json) | 99.899521 s | 94.158–105.179 ms | 0.116339 ms | 141.147755 ms |

The receiver logs a GPUI paint callback on the frame marker. Each trace
joins delivery to the first sampled frame containing that ID and includes
the [CPU measurements](../../server/README.md#receiver-cpu-contention)
for the interval containing delivery. Wait totals count each interval once.
The end-to-end metric ends at the sampled screen transition.
Neither run exceeded the 10% limit for any receiver or Xvfb thread.
The margin is the gap in percentage points from the highest individual
thread wait in either process to that limit. Including clock error, seven Mira → Theo and one Theo → Mira
sample exceeded 200 ms.

| Receiver trace | Delivery to paint p95 | Paint to screen p95 | Total wait | Receiver peak | Xvfb peak | Margin |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Theo](mira/stages.csv) | 50.266 ms | 37.353 ms | 848.463 ms | 2.514% | 4.682% | 5.318 pp |
| [Mira](theo/stages.csv) | 53.905 ms | 46.129 ms | 4971.204 ms | 7.349% | 9.506% | 0.494 pp |

## Supplemental controlled contention

The [Theo → Mira stress capture](supplemental/contended/report.json)
is excluded from the clean pair. It used the same binaries, Xvfb setup
and send cadence. Only Mira’s GPUI thread was pinned to logical CPU 11
for 22 seconds, sharing it with four GPUI test threads. The load came
from a separate build of the Linux GPUI library tests at `1315a421`,
run with `--test-threads=4` on that CPU. The receiver’s original affinity
was restored and the test workload stopped at the end of the window.

The [proxy log](supplemental/contended/proxy.csv) brackets the affinity
changes at Host monotonic times 168919769054944 and 168941770129258 ns.
The UI thread’s runnable wait rose from 17,886,031 to 15,930,101,768 ns.
Grouping the [latencies](supplemental/contended/latency.csv) by first
committed acknowledgement gives these results, including clock error.

| Window | IDs | Remote paint p95 | Over 200 ms |
| --- | --- | ---: | ---: |
| Before | 1–291 | 92.061319 ms | 0 |
| Shared CPU | 292–511 | 370.328605 ms | 188 |
| After | 512–1000 | 117.454257 ms | 6 |
| Full run | 1–1000 | 306.504144 ms | 194 |

The [receiver log](supplemental/contended/mira.csv) covers 38–39 receiver
threads and one Xvfb thread. Total wait was 16.389 s. The receiver peak
was 74.655% and the Xvfb peak was 1.754%. The longest sampling interval
was 754.015 ms. **30 of 134 intervals exceeded 10%.** The diagnostic set
`contended` to true and strict provenance rejected it. The six later misses
at IDs 963–968 share an [interval](supplemental/contended/stages.csv) with
less than 0.1% peak runnable wait. The sampler cannot explain those delays.

### Other excluded diagnostics

Three attempts at Theo → Mira without injected load overlapped unrelated
CPU activity. Strict verification rejected all three. Only the controlled
experiment is archived as supplemental evidence.

| Attempt | Remote paint p95 | Receiver peak | Xvfb peak |
| --- | ---: | ---: | ---: |
| 1 | 270.153 ms | 40.569% | 29.124% |
| 2 | 190.304 ms | 15.123% | 20.607% |
| 3 | 394.205 ms | 89.084% | 32.443% |

## Superseded runs and diagnosis

The previous isolated captures on `cf93fca5` measured 92.358135 ms from
Mira to Theo and 79.034526 ms from Theo to Mira. The next pair on
`014660fe` measured 86.608975 ms and 85.157958 ms after the uncertain-save
fix. Neither pair included scheduler samples. The UI-only sampler on
`f16ebbc4` recorded 82.698714 ms and 97.685919 ms respectively. Those
runs cannot establish wait on raster workers or Xvfb.

Two earlier Mira → Theo runs used `0998fa8e`. The first
measured **419.962106 ms** and the repeat archived in `6cf5ed99` measured
**458.705064 ms**. The reverse direction measured 108.427384 ms.
The first run was available locally for analysis. Only the repeat is in Git.

| Mira → Theo p95 | Entry to first proxy attempt | Entry to first committed Ack | Ack to delivery | Delivery to screen |
| --- | ---: | ---: | ---: | ---: |
| First run | 8.293 ms | 36.931 ms | 29.675 ms | 366.350 ms |
| Repeat | 23.394 ms | 57.819 ms | 36.536 ms | 384.111 ms |
| `cf93fca5` | 17.284 ms | 24.703 ms | 9.769 ms | 60.310 ms |
| `014660fe` | 13.180 ms | 21.008 ms | 9.247 ms | 58.241 ms |

These are independent percentiles. The proxy timestamps the first Ack
after commit. The server trace records sequence numbers without commit
times. The slowest entry to delivery in the two superseded runs took
145.156 ms and 178.337 ms respectively. In the repeat, Theo logged deliveries 553–555 before the
UI inserted 552. Its first sampled frame, 556, arrived 715.347 ms after
delivery. The old traces lack a separate paint timestamp.

The delays came in bursts. All 221 misses in the first run fell between
IDs 312 and 559. The repeat's 327 misses started at 504, with long runs
around 549–764 and 895–1000. Both desktops slowed together. During the
last 100 sends of the repeat, the p95 interval between screen transitions
reached 338 ms on Mira and 327 ms on Theo. There was no fixed retry cadence.

A path-limited bisect from `fd9297d3` (100.296 ms, archived in `56a4b36c`)
to `1315a421` left only `0998fa8e`. The desktop and server hashes
matched between `0998fa8e` and `1315a421`. The driver requires each
enqueue to return `Synced`, so an uncertain save would have stopped the run.
The outbox tests check immediate sends after a healthy save and the
normal 20 ms polling interval while the writer retries an uncertain save.

On `1315a421`, overlapping GPUI suites reproduced 504.191 ms with about
12 seconds of CPU run-queue wait on each desktop's main thread. A repeat
with lighter load measured 124.767 ms on the same binaries. To test the
direction, we pinned only the receiving UI thread in Theo → Mira to a
CPU shared with four GPUI test threads for 22 seconds. Its Linux
`schedstat` wait increased by 15.449 seconds. Remote paint p95 went from
78.296 ms (IDs 1–230) to 289.460 ms (234–454) and back to 79.952 ms
(460–1000). All 99 misses fell inside the contention window. The complete
stress run measured 227.035 ms. These local experiments are excluded from
the final pair.

CPU contention can starve the software-rendered UI in either direction.
The original traces establish the receiver backlog but cannot identify
which other host workload was active. Linux diagnostics now take an
exclusive lock on the GPUI crate directory before capture. Visual tests
share the lock for the test process lifetime. Keep other CPU-intensive
jobs off the host during capture, including tests from other checkouts.
The writer retains its I/O retry backoff. A pending save no longer delays
the next worker tick after confirmation.

An older unarchived run on `03211b69` reportedly measured 212.17 ms
during qualification tests. Its traces remain unverifiable.

## Correctness and provenance

In each direction the proxy dropped 100 first acknowledgements and
verified every retry against its original command. The 1,100 attempts
produced 1,000 distinct operations and rows, with 1,000 unique deliveries
and displays per subscriber. Six observer denials yielded no channel data.
After each capture, a fresh connection resumed at 999, rejected a negative
cursor and denied live access and replay after grant revocation.

### Slowest minimum round-trip time across eight-probe bursts

| Sender | Mira | Theo | Observer |
| --- | ---: | ---: | ---: |
| Mira | 0.079091 ms (108 bursts) | 0.087388 ms (107 bursts) | 0.149905 ms (110 bursts) |
| Theo | 0.110842 ms (108 bursts) | 0.099362 ms (107 bursts) | 0.188824 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify --strict` from rust/ on the capture
host with full Git history to verify the traces and executables.
See the [runbook](../../server/README.md) for capture and reference checks.
