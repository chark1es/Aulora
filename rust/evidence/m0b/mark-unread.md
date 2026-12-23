# Mark unread series on 23 December 2026

Build `33c4896a` follows the
[capture-digest series](capture-digests.md). It adds Mark unread on a
message, closes every menu on a second click of its button, and carries
the fixes from the council review of that branch. The
recorded inputs differ from `17d219bc` in `crates` only.

## Registered series

The plan was the one written at the top of
[`m0b/series.sh`](../../m0b/series.sh), unchanged. No launch failed, no
container setup failed and no start waited. The
[operator log](xvfb/33c4896a/operator.log) records every attempt, each
ending with exit 0 in the capture phase and its capture digest.

Every trial was admitted on its first five-second gate sample, at loads of
4.03–4.73, and completed. Each direction ran its planned three attempts.

- **Mira** completed 3 of 3 attempts, median p95 96.768818 ms. Trial 1
  is the first clean capture at 96.768818 ms.
- **Theo** completed 3 of 3 attempts, median p95 96.8149 ms. Trial 1
  is the first clean capture at 96.8149 ms.

**This build has a qualifying pair.** Mira trial 1 and Theo trial 1 were
the retained pair in the top-level sender directories, with trees
`7f902d51` and `b3f8ee69`, until the [palette-test series](palette-tests.md)
archived them as [Mira 1](supplemental/33c4896a/mira/1/report.json) and
[Theo 1](supplemental/33c4896a/theo/1/report.json). The
[ledger](attempts.json) records all six attempts. The
`17d219bc` pair is archived as Mira 1 and Theo 1 under
`supplemental/17d219bc`, in the same commit.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/33c4896a/mira/1/report.json) | 4.07 | 96.768818 | 0 / 0 | 0 | 5.40 | Retained |
| Theo | [1](supplemental/33c4896a/theo/1/report.json) | 4.23 | 96.8149 | 0 / 0 | 0 | 5.16 | Retained |
| Mira | [2](supplemental/33c4896a/mira/2/report.json) | 4.03 | 98.637296 | 0 / 0 | 0 | 4.89 | Clean |
| Theo | [2](supplemental/33c4896a/theo/2/report.json) | 4.32 | 115.564269 | 1 / 1 | 0 | 5.26 | Contended |
| Mira | [3](supplemental/33c4896a/mira/3/report.json) | 4.73 | 96.142652 | 0 / 0 | 0 | 5.44 | Clean |
| Theo | [3](supplemental/33c4896a/theo/3/report.json) | 4.65 | 94.993566 | 0 / 0 | 0 | 4.90 | Clean |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 46.35–48.30 ms and
paint-to-screen p95 was 31.43–32.85 ms.

The series ran from 17:14 to 17:26 UTC. The p95 values are lower than in
the `17d219bc` series. As in earlier series, they measure the host's
condition at the time, so they do not show that the client got faster.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
of the archived trials are in `traces.zip`, with their digests bound by
`build.json` and by the operator log.

These are local diagnostics. Checkpoint B requires reference hardware.
