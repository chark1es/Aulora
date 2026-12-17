# M0b Linux diagnostic · 17 December 2026

Build commit ba2d62dc40130546fe12b957764ac9897330d19c with Rust 1.100.0 debug,
PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on one Linux
machine. The [manifest](build.json) records executable and evidence SHA-256
digests. Run `python -B m0b/provenance.py --verify` from rust/ with full
history. See the [runbook](../../server/README.md) for reproduction and
reference requirements.

Mira sent 1,000 commands to Theo over 99.899339 seconds between the first
and last entries. The proxy dropped 100 first acknowledgements. Each retry
matched its original command. The [report](report.json) records 1,000 rows,
1,000 unique deliveries and displays per subscriber, and six denials.
No duplicate displays or unauthorized deliveries occurred. A separate WSS
check resumed at 999, rejected a negative cursor and denied both live access
and replay after grant removal.

The slowest minimum round trips across eight-sample bursts were
0.085916 ms (108 bursts) for Mira, 0.083521 ms (108 bursts) for Theo
and 0.078087 ms (111 bursts) for the observer. Maximum combined sender
and receiver error was 0.105918 ms. The 950th corrected latency including
error was 137.781533 ms. The diagnostic samples root-screen markers every
4 ms and uses a dedicated loopback clock responder. No reference desktop
pair has been qualified.
