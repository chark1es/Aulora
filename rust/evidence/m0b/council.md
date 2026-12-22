# Council-round series on 21 December 2026

Build [`9968cb8c`](current.txt) is the end of the PR #146 council round.
It carries the provenance fixes (the pair rule now includes the commit
that supersedes a build, and superseded series are frozen), the GPUI
live-reading fixes G1–G7 with defect 21, and the test fixes T1 and T2.
The [recorded inputs](inputs.txt) differ from `760470d3` in `crates` and
`m0b`.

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
- A direction without a clean capture continued, still alternating, to at
  most six attempts. A direction with one stopped.
- The series started as soon as the load was at or below 6.5, with no
  fixed clock time. Before each start, the operator waited up to 30
  minutes for the load to fall to 6.5. The gate alone decided admission.
- Container setup was retried up to three times. No setup failed.

**Setup failures in the first launch.** The operator first started at
05:54 UTC without the staged Xvfb and xkbcomp on `PATH`. Mira 1–2 and
Theo 1–2 each failed within 2–16 seconds with `RuntimeError` ("Xvfb
exited"). That was before any gate sample, so there was no admission
decision and no measurement. They were first moved aside unregistered.
They are now registered as attempts 1 and 2 of each direction, as
[setup failures](../../m0b/README.md#setup-failures). Their four
directories are kept unchanged, each holding only `cargo.json` and
`failure.txt`, in `xvfb/9968cb8c` with the first launch's
[operator log](xvfb/9968cb8c/operator.log). Provenance checks each record
against the build and the log. The operator was fixed and restarted at
05:57 UTC under the same plan. Only the environment changed. The restart
and its reason are the first line of the new operator log. The registered
trials of the restart are numbered 3–8 after the four failures.

Every registered trial was admitted on its first five-second gate sample,
at loads of 4.13–5.83, and completed. Every trial had warning or
contended scheduler intervals, so neither direction had a clean capture
after three attempts. Both continued to six attempts of the restart. The
plan's cap of six counted the restart's attempts. With the setup failures
registered, each direction has eight.

- **Mira** completed 6 of 8 attempts, median p95 262.0645395 ms. No
  trial was clean.
- **Theo** completed 6 of 8 attempts, median p95 254.727837 ms. No trial
  was clean.

**This build has no qualifying pair.** The ledger records all sixteen
attempts under `9968cb8c` with no tree. The `760470d3` pair stayed in the
top-level directories with its tree record, as historical captures only,
until the [second council-round series](second-council.md) archived it as
[Mira 6](supplemental/760470d3/mira/6/report.json) and
[Theo 6](supplemental/760470d3/theo/6/report.json).

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](xvfb/9968cb8c/mira/1/failure.txt) | — | — | — | — | — | Setup failure |
| Theo | [1](xvfb/9968cb8c/theo/1/failure.txt) | — | — | — | — | — | Setup failure |
| Mira | [2](xvfb/9968cb8c/mira/2/failure.txt) | — | — | — | — | — | Setup failure |
| Theo | [2](xvfb/9968cb8c/theo/2/failure.txt) | — | — | — | — | — | Setup failure |
| Mira | [3](supplemental/9968cb8c/mira/3/report.json) | 4.17 | 295.978982 | 21 / 6 | 0 | 8.04 | Contended |
| Theo | [3](supplemental/9968cb8c/theo/3/report.json) | 4.86 | 262.738089 | 3 / 2 | 0 | 7.33 | Contended |
| Mira | [4](supplemental/9968cb8c/mira/4/report.json) | 4.13 | 242.699351 | 6 / 1 | 0 | 8.27 | Contended |
| Theo | [4](supplemental/9968cb8c/theo/4/report.json) | 4.31 | 219.168638 | 4 / 0 | 0 | 5.76 | Warning |
| Mira | [5](supplemental/9968cb8c/mira/5/report.json) | 4.55 | 256.157373 | 7 / 1 | 0 | 6.74 | Contended |
| Theo | [5](supplemental/9968cb8c/theo/5/report.json) | 4.82 | 246.183574 | 1 / 0 | 0 | 6.05 | Warning |
| Mira | [6](supplemental/9968cb8c/mira/6/report.json) | 5.30 | 267.971706 | 7 / 1 | 0 | 7.18 | Contended |
| Theo | [6](supplemental/9968cb8c/theo/6/report.json) | 4.90 | 246.717585 | 5 / 0 | 0 | 7.85 | Warning |
| Mira | [7](supplemental/9968cb8c/mira/7/report.json) | 5.56 | 220.986404 | 8 / 2 | 0 | 8.15 | Contended |
| Theo | [7](supplemental/9968cb8c/theo/7/report.json) | 5.26 | 283.159377 | 11 / 3 | 0 | 7.21 | Contended |
| Mira | [8](supplemental/9968cb8c/mira/8/report.json) | 5.65 | 285.105234 | 14 / 7 | 0 | 7.71 | Contended |
| Theo | [8](supplemental/9968cb8c/theo/8/report.json) | 5.83 | 350.974768 | 28 / 13 | 0 | 10.16 | Contended |

Each completed trial had 200 sampling intervals. Every gate admitted on
one sample of 5.00 seconds. The setup failures took no gate sample.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements. Each had six observer denials,
zero duplicate displays and zero unauthorized deliveries.
Delivery-to-paint p95 was 130.13–196.73 ms and paint-to-screen p95 was
60.66–95.67 ms.

The series ran from 05:57 to 06:26 UTC. Peak loads during capture were
5.76–10.16. Three Theo trials only warned, and nine trials were
contended. As in earlier series, these p95 values measure the host's
condition at the time. They do not show whether the client got slower.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
are in `traces.zip`, with their digests bound by `build.json`.

These are local diagnostics. Checkpoint B requires reference hardware.
