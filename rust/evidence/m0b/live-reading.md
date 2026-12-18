# Ordered live reading on 18 December

Build [`da2906fa`](current.txt) used the [recorded inputs](inputs.txt),
PostgreSQL 17.11 and two 1440 × 1800 Xvfb displays on the same Linux
host. The [gate](../../m0b/README.md) sampled CPUs 0 and 1 and the
one-minute load every five seconds. The limits were 1.2 busy CPUs and
a load of 7 on 14 available CPUs. Every timeout below recorded 31
samples covering at least 155 seconds and waited the full 160 seconds.

- **Mira** completed 3/4 with median p95 134.166866 ms. Trial 4 was the first clean run at 134.166866 ms.
- **Theo** completed 16/18 with median p95 174.2991435 ms. No trial met the retention criteria.

The [ledger](attempts.json) includes every trial. Each completed run joined
1,000 distinct messages per client to painted rows and sampled frames.
There were zero duplicate displays and zero unauthorized deliveries.
Latencies include clock uncertainty. A warning or contention excludes a
run from retention even when its p95 is lower than the first clean run.
These are local diagnostics. Checkpoint B still requires reference hardware.

| Sender | Trial | Gate samples | Gate seconds | Remote p95 (ms) | Outcome |
| --- | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/da2906fa/mira/1/report.json) | 9 | 45.01 | 469.869508 | Contended |
| Mira | [2](supplemental/da2906fa/mira/2/report.json) | 1 | 5.00 | 127.249408 | Warning |
| Mira | [3](supplemental/da2906fa/mira/3/traces.zip) | 1 | 5.00 | — | Outbox full |
| Mira | [4](supplemental/da2906fa/mira/4/report.json) | 14 | 70.01 | 134.166866 | Retained |
| Theo | [1](supplemental/da2906fa/theo/1/gate.json) | 31 | 160.00 | — | HostBusy |
| Theo | [2](supplemental/da2906fa/theo/2/report.json) | 1 | 5.00 | 173.870329 | Contended |
| Theo | [3](supplemental/da2906fa/theo/3/gate.json) | 31 | 160.00 | — | HostBusy |
| Theo | [4](supplemental/da2906fa/theo/4/report.json) | 1 | 5.00 | 134.648918 | Warning |
| Theo | [5](supplemental/da2906fa/theo/5/report.json) | 1 | 5.00 | 128.923829 | Warning |
| Theo | [6](supplemental/da2906fa/theo/6/report.json) | 1 | 5.00 | 354.349000 | Contended |
| Theo | [7](supplemental/da2906fa/theo/7/report.json) | 5 | 25.00 | 131.963322 | Warning |
| Theo | [8](supplemental/da2906fa/theo/8/report.json) | 1 | 5.00 | 144.304094 | Contended |
| Theo | [9](supplemental/da2906fa/theo/9/report.json) | 2 | 10.00 | 174.727958 | Contended |
| Theo | [10](supplemental/da2906fa/theo/10/report.json) | 6 | 30.01 | 266.389139 | Contended |
| Theo | [11](supplemental/da2906fa/theo/11/report.json) | 5 | 25.00 | 252.733474 | Contended |
| Theo | [12](supplemental/da2906fa/theo/12/report.json) | 5 | 25.00 | 211.989075 | Contended |
| Theo | [13](supplemental/da2906fa/theo/13/report.json) | 1 | 5.00 | 179.716188 | Contended |
| Theo | [14](supplemental/da2906fa/theo/14/report.json) | 1 | 5.00 | 171.482212 | Contended |
| Theo | [15](supplemental/da2906fa/theo/15/report.json) | 1 | 5.00 | 163.493765 | Contended |
| Theo | [16](supplemental/da2906fa/theo/16/report.json) | 1 | 5.00 | 180.219264 | Warning |
| Theo | [17](supplemental/da2906fa/theo/17/report.json) | 1 | 5.00 | 180.906502 | Contended |
| Theo | [18](supplemental/da2906fa/theo/18/report.json) | 2 | 10.00 | 152.998439 | Contended |

Mira trial 3 stopped at entry 313. With only 280 acknowledgements,
the next enqueue hit the 32-entry outbox limit. The sanitized traces
include 281 deliveries on Mira and 302 on Theo. The driver failure
prevented a complete join and no latency estimate was accepted.

## Retention and coverage

The first clean Mira run is archived under [trial 4](supplemental/da2906fa/mira/4/traces.zip).
After 18 Theo attempts, the shared host still produced scheduler warnings
or contention in all 16 completed reverse runs. We stopped there without
a qualifying pair. A quiet runner is still needed to complete selection.
The pair in the top-level sender directories remains historical.

All 19 completed trace archives were unpacked and reduced again. The
display joins, latency and stage files matched their recorded digests.
The separate PostgreSQL fault test ordered B, C and the retry of A the
same way in the database and the sender’s GPUI timeline.

## Display startup on 18 December

On build [`1c8459db`](xvfb/1c8459db/1/cargo.json), the first registered
Mira attempt [failed at startup](xvfb/1c8459db/1/failure.txt). Xvfb
reported that display 267 was already active. Two orphaned Xvfb processes
from the previous checkout revision still held displays 267 and 268.
No gate sample, send or latency observation occurred. Both displays were
released before restarting the series on the GPUI evidence commit.
An earlier all-targets test process ended with SIGTERM before registration.
The complete rerun passed.
