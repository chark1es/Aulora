# M0b Linux diagnostics · 17 December 2026

Build commit cf93fca5b4b51c8e56704628b9c0ac6bfc415973 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
Remote paint includes clock uncertainty and root-screen sampling at
four-millisecond intervals. Both runs are local diagnostics. Checkpoint B
still requires the reference pairs.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.900162 s | 98.946–101.782 ms | 0.068499 ms | 92.358135 ms |
| [Theo → Mira](theo/report.json) | 99.899591 s | 98.926–100.989 ms | 0.078196 ms | 79.034526 ms |

The receiver logs a GPUI paint callback on the frame marker. Each row in
the linked traces gives the operation ID and two durations in nanoseconds,
using the receiver's clock and the first sampled frame containing that ID.
The end-to-end metric still ends at the sampled screen transition.
All 2,000 remote samples were within 200 ms, including clock error.

| Receiver trace | Delivery to paint p95 | Paint to screen p95 |
| --- | ---: | ---: |
| [Theo](mira/stages.csv) | 36.555 ms | 25.410 ms |
| [Mira](theo/stages.csv) | 37.474 ms | 24.878 ms |

## Superseded runs and diagnosis

The new captures supersede both Mira → Theo runs on `0998fa8e`. The first
measured **419.962106 ms** and the repeat archived in `6cf5ed99` measured
**458.705064 ms**. The reverse direction measured 108.427384 ms.
The first run was available locally for analysis. Only the repeat is in Git.

| Mira → Theo p95 | Entry to first proxy attempt | Entry to first committed Ack | Ack to delivery | Delivery to screen |
| --- | ---: | ---: | ---: | ---: |
| First run | 8.293 ms | 36.931 ms | 29.675 ms | 366.350 ms |
| Repeat | 23.394 ms | 57.819 ms | 36.536 ms | 384.111 ms |
| Current | 17.284 ms | 24.703 ms | 9.769 ms | 60.310 ms |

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
The new outbox test checks that the first healthy prepare returns the
send command without waiting for a retry.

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
Storage, retry, revocation and reference measurement behavior are unchanged.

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
| Mira | 0.069265 ms (108 bursts) | 0.079926 ms (107 bursts) | 0.106113 ms (110 bursts) |
| Theo | 0.066826 ms (108 bursts) | 0.063043 ms (108 bursts) | 0.042563 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify --strict` from rust/ on the capture
host with full Git history to verify the traces and executables.
See the [runbook](../../server/README.md) for capture and reference checks.
