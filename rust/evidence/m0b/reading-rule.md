# Reading-rule series on 20 December 2026

Build [`9c594d1a`](current.txt) contains the paint-based reading rule, the
own-post read watermark, the announcement generation token, the first-unseen
row name, the sidebar unread marker and the retained-pair merge fix. The
[recorded inputs](inputs.txt) differ from `975142b7` in `crates` and `m0b`.

## Registered series

Each trial used a fresh database and a fresh PostgreSQL 17.11 container
with slow-statement, checkpoint and lock logging. There were two 1440 × 1800
Xvfb displays. The [admission gate](../../m0b/README.md) limits were 1.2
busy CPUs on CPUs 0 and 1 and a one-minute load of 7 on 14 CPUs.

The plan was fixed before the first trial:

- The build was the clean HEAD at the start. Nothing was committed until
  the series ended.
- Senders alternated, starting with Mira, until each direction had three attempts.
- A direction without a clean capture would have continued, still
  alternating, to at most six attempts. A direction with one stopped.
- Before each start, the operator script waited up to 30 minutes for
  the load to fall to 6.5. The gate alone decided admission.

Both directions had a clean capture after three attempts, so the
series stopped there.

- **Mira** completed 2/3, median p95 99.793652 ms. Trial 2 is the first
  clean capture at 98.689149 ms.
- **Theo** completed 3/3, median p95 100.504424 ms. Trial 1 is the first
  clean capture at 100.504424 ms.

**This build has a qualifying pair.** Mira trial 2 and Theo trial 1
formed the top-level captures until `760470d3`, and are now archived as
[Mira](supplemental/9c594d1a/mira/2/report.json) and
[Theo](supplemental/9c594d1a/theo/1/report.json). Their trees `39c01845`
and `6f361577` were recorded under `9c594d1a` in the
[ledger](attempts.json), which records all six attempts, until the tree
record moved to `760470d3` with the new pair.

| Sender | Trial | Gate samples | Gate seconds | Admitted load | Remote p95 (ms) | Warning / contended intervals | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/9c594d1a/mira/1/gate.json) | 31 | 160.00 | — | — | — | HostBusy |
| Theo | [1](supplemental/9c594d1a/theo/1/report.json) | 1 | 5.00 | 5.00 | 100.504424 | 0 / 0 | Retained |
| Mira | [2](supplemental/9c594d1a/mira/2/report.json) | 1 | 5.00 | 3.48 | 98.689149 | 0 / 0 | Retained |
| Theo | [2](supplemental/9c594d1a/theo/2/report.json) | 1 | 5.00 | 3.88 | 103.655636 | 0 / 0 | Clean |
| Mira | [3](supplemental/9c594d1a/mira/3/report.json) | 1 | 5.00 | 2.98 | 100.898155 | 0 / 0 | Clean |
| Theo | [3](supplemental/9c594d1a/theo/3/report.json) | 1 | 5.00 | 3.09 | 98.210851 | 0 / 0 | Clean |

### Mira trial 1

Before Mira trial 1 the load stayed above 6.5 for the full 30-minute
wait. The operator then started the trial at a load of 23.47. Its
locked build waited about an hour for the shared Cargo package cache,
which other workloads on the host held. The gate then sampled loads from
21.78 down to 10.18. The busy-CPU limit was met in some samples, but the
load limit never was. After 160 seconds the gate rejected the trial as
`HostBusy`. The archive holds only its gate, Cargo manifest and failure
records.

### Setup failures before any trial

Two launches stopped before any trial ran. Neither created an attempt
directory, so the ledger has no entry for them.

1. The first launch was stopped during its initial load wait and relaunched
   detached, because the tool session would have ended it.
2. After a 30-minute wait, Docker refused the fixed host port chosen for
   Mira trial 1's database, `ports are not available … /forwards/expose returned unexpected status: 500`.
   The operator was stopped before `run.py` started. It was relaunched
   with Docker-assigned ports and retries for container setup.

The registered series began with the third launch. Mira trial 1 above is
its first attempt.

## Results

Each completed trial joined 1,000 distinct messages on both clients to
painted rows and sampled screens, using 1,100 attempts for 1,000
operations and 100 deliberately dropped acknowledgements. Each had six
observer denials, zero duplicate displays, zero unauthorized deliveries
and no scheduler warning or contended interval in 200 sampling intervals.
Peak one-minute load during capture was 3.79–4.83. Delivery-to-paint p95
was 42.22–45.38 ms and paint-to-screen p95 was 28.74–30.67 ms.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
for the non-retained trials are in `traces.zip` with their digests bound
by `build.json`.

The previous `5ebc6ec2` pair is archived as
[Mira 7](supplemental/5ebc6ec2/mira/7/traces.zip) and
[Theo 6](supplemental/5ebc6ec2/theo/6/traces.zip). Its tree record moved
to `9c594d1a` with the pair, as the [runbook](../../m0b/README.md) requires.

Theo 1 through Theo 3 ran in a ten-minute quiet window from 00:15 to
00:25. Admitted loads were 2.98–5.00. On `975142b7` they were 5.55–6.91
and most trials were contended. The p95 values of the two builds
therefore measure different host conditions. They do not show whether
the client got faster.

These are local diagnostics. Checkpoint B requires reference hardware.

The [jump-control series](jump-control.md) retained a new pair on
`760470d3` and archived this one as
[Mira 2](supplemental/9c594d1a/mira/2/traces.zip) and
[Theo 1](supplemental/9c594d1a/theo/1/traces.zip).
