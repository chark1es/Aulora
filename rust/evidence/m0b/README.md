# M0b Linux diagnostics · 17 December 2026

Build commit 9c8416ade135fa3f5d5c94ca7d05c6e3eeadc35b used Rust 1.100.0
debug, PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on
one Linux machine. Each direction used a fresh database and profiles.
The figures below include clock uncertainty and root-screen sampling
at four-millisecond intervals. Neither run qualifies a reference pair.

| Diagnostic report | First to last send | Shortest to longest interval | Maximum combined error | Remote paint p95 |
| --- | ---: | ---: | ---: | ---: |
| [Mira → Theo](mira/report.json) | 99.900108 s | 98.660–100.983 ms | 0.083807 ms | 87.528052 ms |
| [Theo → Mira](theo/report.json) | 99.900208 s | 98.137–101.572 ms | 0.133084 ms | 93.844153 ms |

The reverse direction remains the latency risk in this pair. Its
93.84 ms result supersedes the earlier Theo → Mira 197.34 ms capture
from before the final changes. On the preceding build (03211b69), a
Mira → Theo run that overlapped qualification tests reached 212.17 ms,
above the 200 ms reference target. An isolated repeat measured 78.99 ms.
These runs do not isolate the cause of the difference. Both directions
in the table were measured without concurrent checks after the Windows
journal fix.

In each direction the proxy dropped 100 first acknowledgements and
verified every retry against its original command. The 1,100 attempts
produced 1,000 distinct operations and rows, with 1,000 unique deliveries
and displays per subscriber. Six observer denials yielded no channel data.
After each capture, a fresh connection resumed at 999, rejected a negative
cursor and denied live access and replay after grant revocation.

The slowest burst minima for Mira, Theo and the observer were respectively
0.077698, 0.058249 and 0.065211 ms with Mira sending, and 0.108917,
0.086439 and 0.159336 ms with Theo sending. Each run recorded 108, 107
and 110 bursts respectively.

The [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. Run
`python -B m0b/provenance.py --verify` from rust/ with full Git history.
See the [runbook](../../server/README.md) for capture and reference checks.
