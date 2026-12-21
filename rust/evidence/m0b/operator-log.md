# Operator-log series on 21 December 2026

Build [`9f5ab14a`](current.txt) follows the
[second council-round series](second-council.md). The repository's
`*.log` ignore rule had kept `xvfb/9968cb8c/operator.log` out of the
commit that registered the 9968cb8c setup failures, so a clean checkout
failed provenance and the docs link check. This build tracks operator
logs and lets provenance admit that one log by blob ID after its series
was superseded. The change is in `m0b`, which is an input of the series,
so the series was recorded again. The [recorded inputs](inputs.txt)
differ from `1d2dd34b` in `m0b` only.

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
of 3.10–5.12, and completed. Mira trial 1 was clean, so Mira stopped at
three attempts. Theo had no clean capture and ran to six.

- **Mira** completed 3 of 3 attempts, median p95 135.591724 ms. Trial 1
  is the first clean capture at 132.695917 ms.
- **Theo** completed 6 of 6 attempts, median p95 139.5626825 ms. No trial
  was clean.

**This build has no qualifying pair.** The ledger records all nine
attempts under `9f5ab14a` with no tree. The `1d2dd34b` pair stayed in the
top-level directories with its tree record, as historical captures only,
until the [late-log series](late-log.md) archived it.

The transition that made this build current failed strict verification:
the rule admitting the late 9968cb8c log required every later
transition's parents to lack it. `1dc6de78` corrects the rule.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/9f5ab14a/mira/1/report.json) | 3.10 | 132.695917 | 0 / 0 | 0 | 5.22 | Clean |
| Theo | [1](supplemental/9f5ab14a/theo/1/report.json) | 4.03 | 124.837627 | 3 / 0 | 0 | 4.94 | Warning |
| Mira | [2](supplemental/9f5ab14a/mira/2/report.json) | 3.57 | 135.591724 | 2 / 3 | 0 | 5.15 | Contended |
| Theo | [2](supplemental/9f5ab14a/theo/2/report.json) | 4.44 | 126.8469 | 1 / 0 | 0 | 5.82 | Warning |
| Mira | [3](supplemental/9f5ab14a/mira/3/report.json) | 4.12 | 388.242959 | 4 / 3 | 38 | 6.14 | Contended |
| Theo | [3](supplemental/9f5ab14a/theo/3/report.json) | 4.95 | 135.675937 | 1 / 2 | 0 | 5.66 | Contended |
| Theo | [4](supplemental/9f5ab14a/theo/4/report.json) | 4.47 | 143.449428 | 2 / 0 | 0 | 8.10 | Warning |
| Theo | [5](supplemental/9f5ab14a/theo/5/report.json) | 5.12 | 205.390435 | 3 / 1 | 0 | 7.97 | Contended |
| Theo | [6](supplemental/9f5ab14a/theo/6/report.json) | 4.54 | 1360.596018 | 8 / 14 | 98 | 8.52 | Contended |

Theo trial 6 had 199 sampling intervals and every other trial 200. Every
gate admitted on one sample of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using at least 1,100 attempts for 1,000 operations
and 100 deliberately dropped acknowledgements. Mira trial 3 had 38 and
Theo trial 6 had 98 identical retries beyond those 1,100, which flags
them for exclusion. Each trial had six observer denials, zero duplicate
displays and zero unauthorized deliveries. Delivery-to-paint p95 was
55.95–196.36 ms and paint-to-screen p95 was 37.06–93.64 ms.

The series ran from 08:01 to 08:21 UTC. Peak loads during capture were
4.94–8.52. The client code is the same as on `1d2dd34b`, so the
difference from that series measures the host's condition at the time.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
are in `traces.zip`, with their digests bound by `build.json`.

These are local diagnostics. Checkpoint B requires reference hardware.
