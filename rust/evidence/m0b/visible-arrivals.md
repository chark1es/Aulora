# Visible arrivals and server acknowledgements on 18 December 2026

Build `5ebc6ec2` used its original inputs,
PostgreSQL 17.11 and two 1440 × 1800 Xvfb displays. The [admission
gate](../../m0b/README.md) sampled CPUs 0 and 1 and the one-minute host
load every five seconds. The limits were 1.2 busy CPUs and a load of 7
on 14 available CPUs. Each trial used a fresh database.

- **Mira** completed 7/7. Median p95 was 176.629585 ms. Trial 7 was the first clean capture at 127.882018 ms.
- **Theo** completed 5/6. Median p95 was 204.116133 ms. Trial 6 was the first clean capture at 121.911571 ms.

The [ledger](attempts.json) includes every attempt. Latencies include
clock uncertainty. The first complete trial without a warning, contention
or extra retries qualifies for retention in each direction. A timeout
before admission contributes no latency observation.

| Sender | Trial | Gate samples | Gate seconds | Remote p95 (ms) | Outcome |
| --- | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/5ebc6ec2/mira/1/report.json) | 10 | 50.01 | 208.525149 | Contention |
| Mira | [2](supplemental/5ebc6ec2/mira/2/report.json) | 7 | 35.01 | 252.644147 | Contention |
| Mira | [3](supplemental/5ebc6ec2/mira/3/report.json) | 4 | 20.00 | 230.351141 | Contention |
| Mira | [4](supplemental/5ebc6ec2/mira/4/report.json) | 11 | 55.01 | 176.629585 | Contention |
| Mira | [5](supplemental/5ebc6ec2/mira/5/report.json) | 1 | 5.00 | 139.452290 | Warning |
| Mira | [6](supplemental/5ebc6ec2/mira/6/report.json) | 1 | 5.00 | 147.738732 | Warning |
| Mira | [7](supplemental/5ebc6ec2/mira/7/report.json) | 1 | 5.00 | 127.882018 | Retained |
| Theo | [1](supplemental/5ebc6ec2/theo/1/report.json) | 7 | 35.01 | 204.116133 | Contention |
| Theo | [2](supplemental/5ebc6ec2/theo/2/report.json) | 12 | 60.01 | 204.452185 | Contention |
| Theo | [3](supplemental/5ebc6ec2/theo/3/traces.zip) | 9 | 45.01 | — | Interrupted |
| Theo | [4](supplemental/5ebc6ec2/theo/4/report.json) | 5 | 25.00 | 245.754161 | Contention |
| Theo | [5](supplemental/5ebc6ec2/theo/5/report.json) | 1 | 5.00 | 179.419926 | Contention |
| Theo | [6](supplemental/5ebc6ec2/theo/6/report.json) | 1 | 5.00 | 121.911571 | Retained |

The process running Theo trial 3 received SIGTERM during delivery.
Both clients had logged 292 deliveries. The archive includes the
sanitized partial client and backend traces. The trial has no latency
estimate. The next attempt used a new database and fresh displays.

Every completed run joined 1,000 distinct messages on each client to
painted rows and sampled screens. Each had six denials, zero duplicate
displays and zero unauthorized deliveries. Repeating reduction on the
archived traces reproduced the reports and the CSV digests.

The two retained trials each used exactly 1,100 attempts for 1,000
operations and 100 deliberately dropped acknowledgements. Neither had
a scheduler warning or contention flag in 200 sampling intervals.
The previous retained pair from `92449f9e` is archived under
[Mira 7](supplemental/92449f9e/mira/7/traces.zip) and
[Theo 9](supplemental/92449f9e/theo/9/traces.zip).

The [next series](read-state.md) found no qualifying pair on `c7a0b2ed`.
The [series after that](retained-binding.md) found none on `975142b7`.
The [reading-rule series](reading-rule.md) retained a new pair on
`9c594d1a` and archived this one as Mira 7 and Theo 6 above.

These are local diagnostics. Checkpoint B requires reference hardware.
See the [design audit](../../../mockups/rust-app/DESIGN-AUDIT.md) for
the Chromium runs and the [GPUI results](../m0a/gpui.txt) for regression tests.
