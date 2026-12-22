# Final council re-check series on 21 December 2026

Build [`a24b916e`](current.txt) carries the fixes from the final PR #146
council re-check and design-refiner defect 25. In the GPUI client, paging
keeps the end anchor and focuses the last row at the end. A Page Up that
needs an estimate moves focus once, and a waiting Page Up behind another
tab requests no frames. In `m0b`, `run.py` announces each phase,
[`series.sh`](../../m0b/series.sh) logs every attempt's outcome, and
provenance matches the operator log and the registered attempts both
ways and keeps each series append-only while its build is current. The
[recorded inputs](inputs.txt) differ from `1dc6de78` in `crates` and `m0b`.

## Registered series

The plan was fixed before the first trial and is written at the top of
`m0b/series.sh`. Each trial used a fresh PostgreSQL 17.11 container and
database and two 1440 × 1800 Xvfb displays, with the same gate. Senders
alternated from Mira with three attempts each and up to six for a
direction without a clean capture. Every attempt counted, including
setup failures. Before each start the operator waited up to 30 minutes
for the load to fall to 6.5. The operator checked the staged Xvfb and
xkbcomp before fixing the plan. No launch failed and no container setup
failed.

This is the first series whose whole
[operator log](xvfb/a24b916e/operator.log) is registered. Each end line
records the exit status, the last phase `run.py` announced and its
failure. Every attempt ended with exit 0 in the capture phase.

Every trial was admitted on its first five-second gate sample, at loads
of 3.03–4.03, and completed. Mira trial 3 and Theo trial 2 were the
first clean captures. Mira stopped at three attempts. Theo also stopped
at three, because the plan requires three attempts in each direction.

- **Mira** completed 3 of 3 attempts, median p95 125.803921 ms. Trial 3
  is the first clean capture at 132.790868 ms.
- **Theo** completed 3 of 3 attempts, median p95 119.377847 ms. Trial 2
  is the first clean capture at 115.683672 ms.

**This build has a qualifying pair.** Mira trial 3 and Theo trial 2 formed
the top-level captures, now archived as
[Mira 3](supplemental/a24b916e/mira/3/report.json) and
[Theo 2](supplemental/a24b916e/theo/2/report.json). Their trees `453dc926` and `713a7acc` are recorded under
`a24b916e` in the [ledger](attempts.json), which records all six
attempts. The `1dc6de78` entries no longer record a tree. Strict
verification passed with and without `--require-retained` while this
build was current. The [scoped-test series](scoped-tests.md) superseded
it without a pair of its own, so this pair stayed in the top-level
directories as historical captures until the
[capture-digest series](capture-digests.md) archived it.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/a24b916e/mira/1/report.json) | 3.03 | 116.597165 | 1 / 0 | 0 | 4.33 | Warning |
| Theo | [1](supplemental/a24b916e/theo/1/report.json) | 3.51 | 119.377847 | 0 / 1 | 0 | 5.07 | Contended |
| Mira | [2](supplemental/a24b916e/mira/2/report.json) | 4.03 | 125.803921 | 1 / 0 | 0 | 5.01 | Warning |
| Theo | [2](supplemental/a24b916e/theo/2/report.json) | 3.68 | 115.683672 | 0 / 0 | 0 | 5.14 | Retained |
| Mira | [3](supplemental/a24b916e/mira/3/report.json) | 3.79 | 132.790868 | 0 / 0 | 0 | 4.76 | Retained |
| Theo | [3](supplemental/a24b916e/theo/3/report.json) | 3.31 | 201.000163 | 15 / 11 | 0 | 8.61 | Contended |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 55.11–101.91 ms and
paint-to-screen p95 was 37.32–57.08 ms.

The series ran from 09:36 to 09:49 UTC. Peak loads during capture were
4.33–8.61. As in earlier series, these p95 values measure the host's
condition at the time.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
for the non-retained trials are in `traces.zip`, with their digests bound
by `build.json`.

The previous `1dc6de78` pair is archived as
[Mira 4](supplemental/1dc6de78/mira/4/traces.zip) and
[Theo 5](supplemental/1dc6de78/theo/5/traces.zip), beside that series'
other attempts.

These are local diagnostics. Checkpoint B requires reference hardware.
