# Capture-digest series on 21 December 2026

Build `17d219bc` follows the
[scoped-test series](scoped-tests.md). It closes the last three
provenance gaps from the narrow PR #146 re-check:

- A failure after admission, such as a `TimeoutError` while waiting for
  deliveries or screens, is now registered in the capture phase. The
  validated gate record decides admission.
- The operator logs each attempt's capture digest as it ends, and
  provenance checks it against the archived attempt.
- The pinned series that never became current are pinned in the ledger and
  have no setup path.

The change is in `m0b`, which is an input of the series, so the series was
recorded again. The recorded inputs differ from `84b9e276`
in `m0b` only, so the client code is the same.

## Registered series

The plan was the one written at the top of
[`m0b/series.sh`](../../m0b/series.sh), unchanged apart from the new
digest on each end line: fresh PostgreSQL 17.11 containers and databases,
two 1440 × 1800 Xvfb displays, the same gate, senders alternating from
Mira with three attempts each and up to six for a direction without a
clean capture, every attempt counted, including setup failures, and a
wait of up to 30 minutes for the load to fall to 6.5 before each start.
The operator checked the staged Xvfb and xkbcomp before fixing the plan.
No launch failed, no container setup failed and no start waited. The
[operator log](xvfb/17d219bc/operator.log) records every attempt, each
ending with exit 0 in the capture phase and its capture digest. It is the
first series whose log binds each archived attempt to the one that ran.

Every trial was admitted on its first five-second gate sample, at loads of
1.49–5.25, and completed. Mira trial 1 and Theo trial 1 were clean. Each
direction ran its planned three attempts.

- **Mira** completed 3 of 3 attempts, median p95 145.067719 ms. Trial 1
  is the first clean capture at 124.9554 ms.
- **Theo** completed 3 of 3 attempts, median p95 127.643646 ms. Trial 1
  is the first clean capture at 127.643646 ms.

**This build has a qualifying pair.** Mira trial 1 and Theo trial 1 were
the retained pair in the top-level sender directories, with trees
`1f70df73` and `411b2354`, until the [Mark unread series](mark-unread.md)
archived them as [Mira 1](supplemental/17d219bc/mira/1/report.json) and
[Theo 1](supplemental/17d219bc/theo/1/report.json). The
[ledger](attempts.json) records all six attempts. The
`a24b916e` pair is archived as Mira 3 and Theo 2 under
`supplemental/a24b916e`, in the same commit.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/17d219bc/mira/1/report.json) | 1.49 | 124.9554 | 0 / 0 | 0 | 4.26 | Retained |
| Theo | [1](supplemental/17d219bc/theo/1/report.json) | 3.52 | 127.643646 | 0 / 0 | 0 | 5.11 | Retained |
| Mira | [2](supplemental/17d219bc/mira/2/report.json) | 4.49 | 145.067719 | 1 / 0 | 0 | 4.54 | Warning |
| Theo | [2](supplemental/17d219bc/theo/2/report.json) | 4.16 | 113.770027 | 1 / 1 | 0 | 5.60 | Contended |
| Mira | [3](supplemental/17d219bc/mira/3/report.json) | 4.38 | 154.252693 | 2 / 0 | 0 | 6.52 | Warning |
| Theo | [3](supplemental/17d219bc/theo/3/report.json) | 5.25 | 178.104783 | 3 / 8 | 0 | 6.10 | Contended |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 54.22–98.21 ms and
paint-to-screen p95 was 36.77–42.77 ms.

The series ran from 10:54 to 11:07 UTC. Peak loads during capture were
4.26–6.52, lower than in the `84b9e276` series. As in earlier series,
these p95 values measure the host's condition at the time. They do not
show whether the client got slower.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
of the archived trials are in `traces.zip`, with their digests bound by
`build.json` and by the operator log.

These are local diagnostics. Checkpoint B requires reference hardware.
