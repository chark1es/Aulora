# M0b Linux diagnostic · 17 December 2026

Build inputs 977eb4c7cd18b6ce6f69de07f9ae2365998137da.
Rust 1.100.0 debug, PostgreSQL 17.11, Python 3.12, two 1440 × 900
Xvfb screens on one Linux machine. See the [runbook](../../server/README.md)
for data formats, replay instructions and reference requirements.

The verified 1,000-command workload spanned 99.899446 seconds between
first and last command entry. The [report](report.json) covers both
subscribers. The separate post-run WSS check resumed from 999, rejected
a negative cursor and denied an active subscriber and subsequent replay
after grant removal.

Each clock burst had eight samples. The slowest selected round trips
were 0.133293 ms for Mira (108 bursts), 0.130534 ms for Theo (107) and
0.153213 ms for the observer (110). Maximum combined error was 0.132572 ms.
The Xvfb marker is sampled from the root screen every 4 ms. Receipt,
render and socket timestamps alone cannot establish presentation.

Earlier development runs with clock traffic sharing the proxy event loop
exceeded the 1 ms limit and were rejected. This run uses the dedicated
loopback clock responder. No reference desktop pair has been qualified.
