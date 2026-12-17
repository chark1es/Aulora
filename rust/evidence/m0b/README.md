# M0b Linux diagnostics · 17 December 2026

Build commit f16ebbc4aa1ef4a785e3968bd99d0d8c3f1a8570 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
Remote paint includes clock uncertainty and root-screen sampling at
four-millisecond intervals. Both runs are local diagnostics. Checkpoint B
still requires the reference pairs.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.900129 s | 98.998–101.044 ms | 0.085194 ms | 82.698714 ms |
| [Theo → Mira](theo/report.json) | 99.900913 s | 99.054–101.029 ms | 0.109683 ms | 97.685919 ms |

The receiver logs a GPUI paint callback on the frame marker. Each trace
joins delivery to the first sampled frame containing that ID and includes
the [CPU measurements](../../server/README.md#receiver-cpu-contention)
for the interval containing delivery. Wait totals count each interval once.
The end-to-end metric ends at the sampled screen transition.
Neither run exceeded the 10% UI run-queue wait limit in any one-second
sample. All 2,000 remote samples were within 200 ms, including clock error.

| Receiver trace | Delivery to paint p95 | Paint to screen p95 | Total UI wait | Peak wait | Peak load / CPUs |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Theo](mira/stages.csv) | 38.657 ms | 26.824 ms | 48.362 ms | 0.915% | 4.24 / 14 |
| [Mira](theo/stages.csv) | 37.875 ms | 26.504 ms | 51.651 ms | 1.692% | 3.53 / 14 |

## Superseded runs and diagnosis

The previous isolated captures on `cf93fca5` measured 92.358135 ms from
Mira to Theo and 79.034526 ms from Theo to Mira. The next pair on
`014660fe` measured 86.608975 ms and 85.157958 ms after the uncertain-save
fix. Neither pair included scheduler samples.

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
| Mira | 0.060139 ms (108 bursts) | 0.081087 ms (108 bursts) | 0.139518 ms (110 bursts) |
| Theo | 0.064782 ms (108 bursts) | 0.082210 ms (107 bursts) | 0.075128 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify --strict` from rust/ on the capture
host with full Git history to verify the traces and executables.
See the [runbook](../../server/README.md) for capture and reference checks.
