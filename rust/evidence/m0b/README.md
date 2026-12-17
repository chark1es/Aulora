# M0b Linux diagnostics · 17 December 2026

Build commit 0998fa8ee7acdbc32b02702a80013d6537cf9594 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
The figures below include clock uncertainty and root-screen sampling
at four-millisecond intervals. Neither run qualifies a reference pair.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.899929 s | 81.746–118.456 ms | 0.115495 ms | 458.705064 ms |
| [Theo → Mira](theo/report.json) | 99.900518 s | 93.335–106.105 ms | 0.096866 ms | 108.427384 ms |

Mira → Theo exceeded the 200 ms reference target twice on this build.
The first diagnostic measured 419.962106 ms and the table records the
repeat with fresh profiles and no concurrent test suite. The repeat's
receiver took 384.111 ms at p95 from delivery to display, measured on its
own clock. The traces do not establish the cause. Checkpoint B remains open.

The earlier Mira → Theo run on 03211b69 overlapped qualification tests
and reportedly reached 212.17 ms, above the 200 ms reference target.
That capture is uncommitted and unverifiable. The two runs above were
measured separately without concurrent checks. They cannot establish
the cause of the earlier result.

In each direction the proxy dropped 100 first acknowledgements and
verified every retry against its original command. The 1,100 attempts
produced 1,000 distinct operations and rows, with 1,000 unique deliveries
and displays per subscriber. Six observer denials yielded no channel data.
After each capture, a fresh connection resumed at 999, rejected a negative
cursor and denied live access and replay after grant revocation.

## Slowest minimum round-trip time across eight-probe bursts

| Sender | Mira | Theo | Observer |
| --- | ---: | ---: | ---: |
| Mira | 0.079725 ms (108 bursts) | 0.103947 ms (107 bursts) | 0.207138 ms (110 bursts) |
| Theo | 0.090713 ms (108 bursts) | 0.096704 ms (107 bursts) | 0.144621 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify` from rust/ on the capture host with full Git
history. This hashes both executables against the recorded digests.
See the [runbook](../../server/README.md) for capture and reference checks.
