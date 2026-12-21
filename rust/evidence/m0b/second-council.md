# Second council-round series on 21 December 2026

Build [`1d2dd34b`](current.txt) is the end of the second PR #146 council
round. It carries the provenance fixes R1–R3 (superseded builds come
from history, a build becomes current once, quiet merges are skipped,
and pre-gate setup failures are registered and checked) and the GPUI
fixes R4–R10. The [recorded inputs](inputs.txt) differ from `9968cb8c`
in `crates` and `m0b`.

## Registered series

Each trial used a fresh database and a fresh PostgreSQL 17.11 container
with slow-statement (10 ms), checkpoint and lock-wait logging, on a
Docker-assigned port. There were two 1440 × 1800 Xvfb displays. The
[admission gate](../../m0b/README.md) limits were 1.2 busy CPUs on CPUs 0
and 1 and a one-minute load of 7 on 14 CPUs.

The plan was fixed before the first trial:

- The build was the clean HEAD at the start. Nothing was committed until
  the series ended.
- Senders alternated, starting with Mira, until each direction had three
  attempts.
- A direction without a clean capture would have continued, still
  alternating, to at most six attempts. A direction with one stopped.
- Every attempt counted, including a
  [setup failure](../../m0b/README.md#setup-failures) before any gate
  sample.
- The series started as soon as the load was at or below 6.5, with no
  fixed clock time. Before each start, the operator waited up to 30
  minutes for the load to fall to 6.5. The gate alone decided admission.
- Container setup was retried up to three times. No setup failed.

Before fixing the plan, the operator checked that the staged Xvfb and
xkbcomp were on `PATH` and that their libraries resolved. The first line
of its log records both. No launch failed, so this series has no setup
failures.

Every trial was admitted on its first five-second gate sample, at loads
of 2.62–5.58, and completed. Trial 3 was the first clean capture in both
directions, so the series stopped at three attempts each.

- **Mira** completed 3 of 3 attempts, median p95 120.158911 ms. Trial 3
  is the first clean capture at 133.299957 ms.
- **Theo** completed 3 of 3 attempts, median p95 126.283856 ms. Trial 3
  is the first clean capture at 126.283856 ms.

**This build has a qualifying pair.** Mira trial 3 and Theo trial 3
formed the top-level captures until `1dc6de78`, and are now archived as
[Mira](supplemental/1d2dd34b/mira/3/report.json) and
[Theo](supplemental/1d2dd34b/theo/3/report.json). Their trees `96b417fc` and `831e79c9` are recorded under
`1d2dd34b` in the [ledger](attempts.json), which records all six
attempts. The `760470d3` entries no longer record a tree.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/1d2dd34b/mira/1/report.json) | 2.62 | 103.498035 | 1 / 0 | 0 | 4.52 | Warning |
| Theo | [1](supplemental/1d2dd34b/theo/1/report.json) | 3.42 | 116.815745 | 1 / 0 | 0 | 5.21 | Warning |
| Mira | [2](supplemental/1d2dd34b/mira/2/report.json) | 3.93 | 120.158911 | 1 / 0 | 0 | 5.49 | Warning |
| Theo | [2](supplemental/1d2dd34b/theo/2/report.json) | 5.58 | 200.24259 | 0 / 0 | 3 | 6.11 | Extra retries |
| Mira | [3](supplemental/1d2dd34b/mira/3/report.json) | 4.87 | 133.299957 | 0 / 0 | 0 | 7.34 | Retained |
| Theo | [3](supplemental/1d2dd34b/theo/3/report.json) | 5.41 | 126.283856 | 0 / 0 | 0 | 5.37 | Retained |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements. Theo trial 2 also had three
identical retries beyond those 1,100, which flags it for exclusion. Each
trial had six observer denials, zero duplicate displays and zero
unauthorized deliveries. Delivery-to-paint p95 was 50.22–94.58 ms and
paint-to-screen p95 was 33.65–51.42 ms.

The series ran from 07:39 to 07:51 UTC. Peak loads during capture were
4.52–7.34. As in earlier series, these p95 values measure the host's
condition at the time. They do not show whether the client got faster.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
for the non-retained trials are in `traces.zip`, with their digests bound
by `build.json`.

The previous `760470d3` pair is archived as
[Mira 6](supplemental/760470d3/mira/6/traces.zip) and
[Theo 6](supplemental/760470d3/theo/6/traces.zip), beside that series'
other attempts.

These are local diagnostics. Checkpoint B requires reference hardware.

The [operator-log series](operator-log.md) superseded this build with
no qualifying pair, so the Mira 3 and Theo 3 pair stayed in the top-level
directories with its tree record until the [late-log series](late-log.md)
archived it.
