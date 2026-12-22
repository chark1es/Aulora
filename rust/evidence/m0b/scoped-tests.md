# Scoped-test series on 21 December 2026

Build [`84b9e276`](current.txt) follows the
[final re-check series](final-recheck.md). Once `a24b916e` registered its
whole operator log, the M0b unit test for the 9968cb8c setup failures
failed: it copied only the 9968cb8c records but verified the whole
ledger, which now named a series whose log the copy lacked. This build
scopes that test, and its neighbour, to the series they copy, with the
same checks. The change is in `m0b`, which is an input of the series, so
the series was recorded again. The [recorded inputs](inputs.txt) differ
from `a24b916e` in `m0b` only, so the client code is the same.

## Registered series

The plan was the one written at the top of
[`m0b/series.sh`](../../m0b/series.sh), unchanged: fresh PostgreSQL
17.11 containers and databases, two 1440 × 1800 Xvfb displays, the same
gate, senders alternating from Mira with three attempts each and up to
six for a direction without a clean capture, every attempt counted,
including setup failures, and a wait of up to 30 minutes for the load to
fall to 6.5 before each start. The operator checked the staged Xvfb and
xkbcomp before fixing the plan. No launch failed and no container setup
failed. The [operator log](xvfb/84b9e276/operator.log) records every
attempt, each ending with exit 0 in the capture phase. Four starts
waited 30–60 seconds for the load to fall to 6.5.

Every trial was admitted on its first five-second gate sample, at loads
of 3.96–5.84, and completed. Theo trial 2 was clean, so Theo stopped at
three attempts. Mira had no clean capture and ran to six.

- **Mira** completed 6 of 6 attempts, median p95 191.6575845 ms. No trial
  was clean.
- **Theo** completed 3 of 3 attempts, median p95 152.808755 ms. Trial 2
  is the first clean capture at 152.808755 ms.

**This build has no qualifying pair.** The ledger records all nine
attempts under `84b9e276` with no tree. The `a24b916e` pair stayed in the
top-level directories with its tree record, as historical captures only,
until the [capture-digest series](capture-digests.md) archived it. Strict
verification passed without `--require-retained` and failed with it while
this build was current.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/84b9e276/mira/1/report.json) | 3.96 | 169.27669 | 3 / 3 | 0 | 6.09 | Contended |
| Theo | [1](supplemental/84b9e276/theo/1/report.json) | 5.37 | 160.092572 | 4 / 0 | 0 | 7.31 | Warning |
| Mira | [2](supplemental/84b9e276/mira/2/report.json) | 5.80 | 201.926674 | 13 / 1 | 0 | 7.96 | Contended |
| Theo | [2](supplemental/84b9e276/theo/2/report.json) | 4.63 | 152.808755 | 0 / 0 | 0 | 4.68 | Clean |
| Mira | [3](supplemental/84b9e276/mira/3/report.json) | 4.63 | 193.768638 | 23 / 2 | 0 | 9.44 | Contended |
| Theo | [3](supplemental/84b9e276/theo/3/report.json) | 5.14 | 129.528761 | 1 / 0 | 0 | 6.08 | Warning |
| Mira | [4](supplemental/84b9e276/mira/4/report.json) | 5.71 | 148.820623 | 1 / 0 | 0 | 8.35 | Warning |
| Mira | [5](supplemental/84b9e276/mira/5/report.json) | 5.84 | 195.587512 | 11 / 5 | 0 | 8.11 | Contended |
| Mira | [6](supplemental/84b9e276/mira/6/report.json) | 5.39 | 189.546531 | 19 / 3 | 0 | 8.50 | Contended |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 58.90–118.42 ms and
paint-to-screen p95 was 40.58–55.06 ms.

The series ran from 09:53 to 10:15 UTC. Peak loads during capture were
4.68–9.44, higher than in the previous series. As in earlier series,
these p95 values measure the host's condition at the time. They do not
show whether the client got slower.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
are in `traces.zip`, with their digests bound by `build.json`.

These are local diagnostics. Checkpoint B requires reference hardware.
