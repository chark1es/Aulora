# M0b Linux diagnostics · 17 December 2026

Build commit 37a53ef1b745833ef8ae93ba6be598f9fe697494 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
The figures below include clock uncertainty and root-screen sampling
at four-millisecond intervals. Neither run qualifies a reference pair.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.899668 s | 95.591–104.475 ms | 0.083239 ms | 100.100864 ms |
| [Theo → Mira](theo/report.json) | 99.899568 s | 98.277–102.319 ms | 0.086227 ms | 108.417776 ms |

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
| Mira | 0.081153 ms (108 bursts) | 0.067641 ms (107 bursts) | 0.122598 ms (110 bursts) |
| Theo | 0.085874 ms (108 bursts) | 0.101231 ms (107 bursts) | 0.169906 ms (110 bursts) |

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify` from rust/ on the capture host with full Git
history. This hashes both executables against the recorded digests.
See the [runbook](../../server/README.md) for capture and reference checks.
