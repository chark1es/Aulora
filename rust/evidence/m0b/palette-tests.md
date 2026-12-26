# Palette-test series on 23 December 2026

Build [`f7175447`](https://github.com/chark1es/Aulora/commit/f717544705d669eaeab388c2c083dc2e15ddf4d5) follows the
[Mark unread series](mark-unread.md). It changes one test file. Four
read-state tests opened the palette with Ctrl+K, which does nothing on
macOS. They now open it directly. Test files are part of `crates`, which is
an input of the series, so the series was recorded again. The
[recorded inputs](https://github.com/chark1es/Aulora/blob/fd751ae173bb6e4fa8fabb971fcd109499ae89a5/rust/evidence/m0b/inputs.txt)
differ from `33c4896a` in that file only, so
the client code is the same.

## Registered series

The plan was the one written at the top of
[`m0b/series.sh`](../../m0b/series.sh), unchanged. No launch failed, no
container setup failed and no start waited. The
[operator log](xvfb/f7175447/operator.log) records every attempt, each
ending with exit 0 in the capture phase and its capture digest.

Every trial was admitted on its first five-second gate sample, at loads of
3.01–4.83, and completed. Each direction ran its planned three attempts.

- **Mira** completed 3 of 3 attempts, median p95 102.208939 ms. Trial 1
  is the first clean capture at 112.069265 ms.
- **Theo** completed 3 of 3 attempts, median p95 106.200574 ms. Trial 1
  is the first clean capture at 110.806956 ms.

**This build has a qualifying pair.** Mira trial 1 and Theo trial 1 are
the retained pair in the top-level sender directories, with trees
`a359fef9` and `56545fcb` recorded in the [ledger](attempts.json). The
`33c4896a` pair is archived as Mira 1 and Theo 1 under
`supplemental/33c4896a`, in the same commit.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](mira/report.json) | 3.01 | 112.069265 | 0 / 0 | 0 | 5.38 | Retained |
| Theo | [1](theo/report.json) | 4.35 | 110.806956 | 0 / 0 | 0 | 5.71 | Retained |
| Mira | [2](supplemental/f7175447/mira/2/report.json) | 4.83 | 102.208939 | 1 / 0 | 0 | 5.71 | Warning |
| Theo | [2](supplemental/f7175447/theo/2/report.json) | 4.49 | 106.200574 | 0 / 0 | 0 | 5.43 | Clean |
| Mira | [3](supplemental/f7175447/mira/3/report.json) | 4.60 | 99.867621 | 0 / 0 | 0 | 5.16 | Clean |
| Theo | [3](supplemental/f7175447/theo/3/report.json) | 4.78 | 97.726356 | 1 / 0 | 0 | 5.22 | Warning |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations and 100
deliberately dropped acknowledgements, with no extra retries. Each had
six observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 46.85–50.38 ms and
paint-to-screen p95 was 31.21–33.14 ms.

The series ran from 17:39 to 17:51 UTC. Its p95 values differ from the
`33c4896a` series although the client code is the same, which shows how
much they follow the host's condition at the time.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
of the archived trials are in `traces.zip`, with their digests bound by
`build.json` and by the operator log.

These are local diagnostics. Checkpoint B requires reference hardware.
