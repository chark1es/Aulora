# M0b Linux diagnostics · 17 December 2026

Build commit 03211b69064bbe4cdba10bd119609f7e254a9569 used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
The figures below include clock uncertainty and root-screen sampling
at four-millisecond intervals. Neither run qualifies a reference pair.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.899894 s | 97.643–102.203 ms | 0.076941 ms | 78.991574 ms |
| [Theo → Mira](theo/report.json) | 99.899900 s | 91.406–108.177 ms | 0.104310 ms | 112.444772 ms |

The reverse direction remains the latency risk in this pair. Its
112.44 ms result supersedes the earlier Theo → Mira 197.34 ms capture
from before the final changes. A separate Mira → Theo run on this build
overlapped local qualification tests and reached 212.167501 ms p95,
above the 200 ms reference target. The table uses the repeat without
concurrent checks. These runs do not isolate the cause of the difference.

In each direction the proxy dropped 100 first acknowledgements and
verified every retry against its original command. The 1,100 attempts
produced 1,000 distinct operations and rows, with 1,000 unique deliveries
and displays per subscriber. Six observer denials yielded no channel data.
After each capture, a fresh connection resumed at 999, rejected a negative
cursor and denied live access and replay after grant revocation.

The slowest burst minima for Mira, Theo and the observer were respectively
0.062028, 0.066632 and 0.201809 ms with Mira sending, and 0.088341,
0.102640 and 0.140423 ms with Theo sending. Each run recorded 108, 107
and 110 bursts respectively.

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify` from rust/ with full Git history.
See the [runbook](../../server/README.md) for capture and reference checks.
