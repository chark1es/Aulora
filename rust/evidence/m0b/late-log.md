# Late-log series on 21 December 2026

Build [`1dc6de78`](current.txt) follows the
[operator-log series](operator-log.md). On `9f5ab14a` the rule that
admits the late `xvfb/9968cb8c/operator.log` required every later
build transition's parents to lack the log. The transition that made
`9f5ab14a` current therefore failed the 9968cb8c freeze. This build
allows exactly one commit after the span to touch the log, and it must
add exactly the pinned blob, which HEAD still holds. The change is in
`m0b`, so the series was recorded again. The
[recorded inputs](inputs.txt) differ from `1d2dd34b` and `9f5ab14a` in
`m0b` only, so the client code is the same.

## Registered series

The setup and plan were those of the
[second council-round series](second-council.md): fresh PostgreSQL 17.11
containers and databases, two 1440 × 1800 Xvfb displays, the same gate,
senders alternating from Mira with three attempts each and up to six for
a direction without a clean capture, every attempt counted, including
setup failures, and a wait of up to 30 minutes for the load to fall to
6.5 before each start. The operator checked the staged Xvfb and xkbcomp
before fixing the plan. No launch failed and no container setup failed.

Every trial was admitted on its first five-second gate sample, at loads
of 2.80–5.10, and completed. Neither direction had a clean capture after
three attempts. Mira trial 4 and Theo trial 5 were the first clean
captures, and each direction stopped there.

- **Mira** completed 4 of 4 attempts, median p95 150.8007935 ms. Trial 4
  is the first clean capture at 120.753232 ms.
- **Theo** completed 5 of 5 attempts, median p95 153.075662 ms. Trial 5
  is the first clean capture at 143.599245 ms.

**This build had a qualifying pair.** Mira trial 4 and Theo trial 5
formed the top-level Mira and Theo captures, with trees `95f022d2` and
`81f8d0ff` recorded under `1dc6de78` in the [ledger](attempts.json),
which records all nine attempts, until the
[final re-check series](final-recheck.md) archived them as
[Mira 4](supplemental/1dc6de78/mira/4/report.json) and
[Theo 5](supplemental/1dc6de78/theo/5/report.json).

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/1dc6de78/mira/1/report.json) | 2.80 | 235.250315 | 3 / 1 | 0 | 5.77 | Contended |
| Theo | [1](supplemental/1dc6de78/theo/1/report.json) | 5.03 | 221.058342 | 6 / 7 | 0 | 6.34 | Contended |
| Mira | [2](supplemental/1dc6de78/mira/2/report.json) | 5.06 | 135.240188 | 3 / 0 | 0 | 5.56 | Warning |
| Theo | [2](supplemental/1dc6de78/theo/2/report.json) | 4.53 | 153.075662 | 0 / 2 | 0 | 5.58 | Contended |
| Mira | [3](supplemental/1dc6de78/mira/3/report.json) | 4.76 | 166.361399 | 2 / 0 | 0 | 6.37 | Warning |
| Theo | [3](supplemental/1dc6de78/theo/3/report.json) | 5.10 | 177.740749 | 1 / 0 | 0 | 5.58 | Warning |
| Mira | [4](supplemental/1dc6de78/mira/4/report.json) | 4.54 | 120.753232 | 0 / 0 | 0 | 5.42 | Retained |
| Theo | [4](supplemental/1dc6de78/theo/4/report.json) | 3.93 | 141.267225 | 1 / 0 | 0 | 5.24 | Warning |
| Theo | [5](supplemental/1dc6de78/theo/5/report.json) | 4.41 | 143.599245 | 0 / 0 | 0 | 5.67 | Retained |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 59.24–134.94 ms and
paint-to-screen p95 was 38.91–61.72 ms.

The series ran from 08:24 to 08:43 UTC. Peak loads during capture were
5.24–6.37. As in earlier series, these p95 values measure the host's
condition at the time.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
for the non-retained trials are in `traces.zip`, with their digests bound
by `build.json`.

The previous `1d2dd34b` pair is archived as
[Mira 3](supplemental/1d2dd34b/mira/3/traces.zip) and
[Theo 3](supplemental/1d2dd34b/theo/3/traces.zip), beside that series'
other attempts.

These are local diagnostics. Checkpoint B requires reference hardware.
