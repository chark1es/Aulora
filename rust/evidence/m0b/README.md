# M0b Linux diagnostics · 17 December 2026

Build commit 2a2ec627e187bcf017bd879fbecff8424d7e98bd used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
Remote paint includes clock uncertainty and root-screen sampling at
four-millisecond intervals. Both runs are local diagnostics. Checkpoint B
still requires the reference pairs.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.899273 s | 99.007–101.362 ms | 0.081019 ms | 101.472950 ms |
| [Theo → Mira](theo/report.json) | 99.899910 s | 98.958–100.991 ms | 0.074132 ms | 76.907465 ms |

Each trace joins delivery to the GPUI paint callback on the first frame
observed with that ID, then to the sampled screen transition. Wait totals
count intervals once. All 2,000 remote samples in the retained pair were
within 200 ms including clock uncertainty.

| Receiver trace | Delivery to paint p95 | Paint to screen p95 | Total wait | Intervals |
| --- | ---: | ---: | ---: | ---: |
| [Theo](mira/stages.csv) | 37.180 ms | 25.549 ms | 237.799 ms | 200 |
| [Mira](theo/stages.csv) | 37.284 ms | 24.764 ms | 216.030 ms | 200 |

## All attempts with the new gate

The [Linux sampler](../../server/README.md#receiver-cpu-contention) now
uses 500 ms sleeps. Each path peak is the largest sum of receiver and Xvfb
thread waits divided by elapsed time in the same interval. The individual
peaks can occur at different times. We repeated warnings (aggregate ≥5%)
and failures (aggregate >10% or any thread >5%) with a fresh database.
The table includes excluded attempts. Only retained runs supply the traces
above. The first pair ran at `738425de`. We repeated both directions
after refactoring the summary to compute each severity count once.
Passing this screen cannot establish contention-free performance.

| Direction | Attempt | Path peak | Receiver peak | Xvfb peak | Remote paint p95 | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Mira → Theo | 1 | 6.818% | 2.607% | 1.732% | 74.535324 ms | Warning |
| Mira → Theo | 2 | 3.202% | 1.090% | 1.256% | 101.472950 ms | Retained |
| Theo → Mira | 1 | 3.604% | 1.858% | 1.703% | 80.357076 ms | Superseded |
| Theo → Mira | 2 | 14.892% | 3.048% | 5.695% | 98.861571 ms | Flagged |
| Theo → Mira | 3 | 3.245% | 0.629% | 1.734% | 9627.136062 ms | Partial, timed out |
| Theo → Mira | 4 | 31.341% | 8.070% | 7.545% | 123.932243 ms | Flagged |
| Theo → Mira | 5 | 21.972% | 5.579% | 3.673% | 101.976693 ms | Flagged |
| Theo → Mira | 6 | 7.731% | 2.451% | 3.793% | 91.910495 ms | Warning |
| Theo → Mira | 7 | 13.804% | 3.753% | 2.817% | 88.907877 ms | Flagged |
| Theo → Mira | 8 | 10.008% | 5.109% | 3.387% | 98.237431 ms | Flagged |
| Theo → Mira | 9 | 4.058% | 1.639% | 0.875% | 76.907465 ms | Retained |

Theo → Mira attempt 3 timed out before the 500-commit milestone. The
sender logged repeated disconnects. Only 203 of 224 entries reached a
sampled receiver frame. For this attempt alone, the reported p95 uses just
those 203 matches with clock uncertainty. The peaks cover the 115 intervals
from first delivery through the last observed display. The full 1,000-message
p95 is unavailable. The low receiver waits do not explain the interruption.

## What the previous captures show

At `5779f62d`, 24 of 135 Theo → Mira intervals exceeded 10% aggregate.
The peak was 35.06% although the busiest single thread reached only 9.51%.
Grouping deliveries by peak thread wait in their arrival interval, nearest-rank
p95 including error was 184.306 ms at ≥5% (128 messages) versus 120.765 ms
below 2% (762 messages). The full run measured 141.148 ms. This association
motivates the tighter limits. It does not establish causation.

Mira → Theo reached 17.81% aggregate in one interval. Its rise from about
85 ms on earlier builds to **112.449 ms** remains unexplained. All seven
samples above 200 ms (981–983 and 985–988, within IDs 981–990) arrived
in intervals with peak thread wait ≤0.66% and aggregate wait below 2%.
The sampler cannot explain that tail. The new local runs do not resolve
it. Reference-hardware measurements remain required.

## Supplemental controlled contention

The [Theo → Mira stress capture](supplemental/contended/report.json)
predates this gate. It used the previous pair’s binaries at `ab0bbed6`,
Xvfb setup and send cadence. Only Mira’s GPUI thread was pinned to logical CPU 11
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
CPU activity. Strict verification rejected all three. These three attempts also predate the new gate.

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
| Mira | 0.082033 ms (108 bursts) | 0.080964 ms (107 bursts) | 0.055223 ms (110 bursts) |
| Theo | 0.082593 ms (108 bursts) | 0.062158 ms (107 bursts) | 0.093622 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify --strict` from rust/ on the capture
host with full Git history to verify the traces and executables.
See the [runbook](../../server/README.md) for capture and reference checks.
