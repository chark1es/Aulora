# Jump-control series on 20 December 2026

Build [`760470d3`](current.txt) is the end of the PR #146 code rounds. It
contains the 20 December reading-rule fixes (defects 9–14), the owner's
decisions on them, and the 21 December jump-control fixes (defects 15–20):
one count and one target for the jump control, focus that survives the
control disappearing, the accessibility Click path, a landing step that
keeps one whole line of context after a width change, Esc on the control
with a spoken confirmation, and a set of this device's operation IDs. The
[recorded inputs](inputs.txt) differ from `9c594d1a` in `crates` and
`licenses`.

## Registered series

Each trial used a fresh database and a fresh PostgreSQL 17.11 container
with slow-statement, checkpoint and lock logging, on a Docker-assigned
port. There were two 1440 × 1800 Xvfb displays. The
[admission gate](../../m0b/README.md) limits were 1.2 busy CPUs on CPUs 0
and 1 and a one-minute load of 7 on 14 CPUs.

The plan was fixed before the first trial and is the plan of the
[reading-rule series](reading-rule.md):

- The build was the clean HEAD at the start. Nothing was committed until
  the series ended.
- Senders alternated, starting with Mira, until each direction had three
  attempts.
- A direction without a clean capture continued, still alternating, to at
  most six attempts. A direction with one stopped.
- Before each start, the operator script waited up to 30 minutes for the
  load to fall to 6.5. The gate alone decided admission.
- Container setup was retried up to three times. No setup failed.

The operator was registered at 11:51 to start at 23:00, when the host is
usually quietest. At 16:20 the load was 2.79, and the operator was stopped
before its first trial, with no attempt directory and no container, and
restarted to start at once. Only the start time changed. The restart and
its reason are in the operator's log.

Every trial was admitted on its first five-second gate sample, at loads of
2.89–6.51, and completed. Trials 1–5 in each direction had contended
scheduler intervals, and Mira 5 also needed one extra retry, so neither
direction had a clean capture after three attempts. Both continued to
six. Trial 6 was the first clean capture in each direction.

- **Mira** completed 6/6, median p95 233.145954 ms. Trial 6 is the first
  clean capture at 121.743551 ms.
- **Theo** completed 6/6, median p95 194.994286 ms. Trial 6 is the first
  clean capture at 128.04331 ms.

**This build has a qualifying pair.** Mira trial 6 and Theo trial 6
formed the top-level captures until `1d2dd34b`, and are now archived as
[Mira](supplemental/760470d3/mira/6/report.json) and
[Theo](supplemental/760470d3/theo/6/report.json). Their trees `ddeffa9f`
and `3cee4eec` were recorded under `760470d3` in the
[ledger](attempts.json), which records all twelve attempts, until the
tree record moved to `1d2dd34b` with the new pair. The `9c594d1a` entries no longer record a tree.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/760470d3/mira/1/report.json) | 2.89 | 256.036748 | 28 / 38 | 0 | 9.87 | Contended |
| Theo | [1](supplemental/760470d3/theo/1/report.json) | 5.58 | 409.382474 | 3 / 50 | 0 | 11.96 | Contended |
| Mira | [2](supplemental/760470d3/mira/2/report.json) | 5.41 | 344.462155 | 16 / 163 | 0 | 16.71 | Contended |
| Theo | [2](supplemental/760470d3/theo/2/report.json) | 6.33 | 192.417729 | 23 / 3 | 0 | 10.71 | Contended |
| Mira | [3](supplemental/760470d3/mira/3/report.json) | 6.08 | 185.741116 | 28 / 18 | 0 | 11.92 | Contended |
| Theo | [3](supplemental/760470d3/theo/3/report.json) | 6.49 | 213.506356 | 48 / 34 | 0 | 11.81 | Contended |
| Mira | [4](supplemental/760470d3/mira/4/report.json) | 6.51 | 210.255161 | 78 / 39 | 0 | 11.80 | Contended |
| Theo | [4](supplemental/760470d3/theo/4/report.json) | 5.95 | 197.570844 | 10 / 5 | 0 | 8.67 | Contended |
| Mira | [5](supplemental/760470d3/mira/5/report.json) | 5.61 | 513.753511 | 17 / 52 | 1 | 16.16 | Contended |
| Theo | [5](supplemental/760470d3/theo/5/report.json) | 4.85 | 169.695728 | 8 / 11 | 0 | 9.59 | Contended |
| Mira | [6](supplemental/760470d3/mira/6/report.json) | 4.86 | 121.743551 | 0 / 0 | 0 | 5.31 | Retained |
| Theo | [6](supplemental/760470d3/theo/6/report.json) | 4.03 | 128.04331 | 0 / 0 | 0 | 5.17 | Retained |

Each trial had 200 sampling intervals. Every gate admitted on one sample
of 5.00 seconds.

## Results

Each trial joined 1,000 distinct messages on both clients to painted rows
and sampled screens, using 1,100 attempts for 1,000 operations (1,101 in
Mira 5) and 100 deliberately dropped acknowledgements. Each had six
observer denials, zero duplicate displays and zero unauthorized
deliveries. Delivery-to-paint p95 was 46.09–248.71 ms and paint-to-screen
p95 was 32.38–130.22 ms. The two clean trials had 46.09 and 46.75 ms
delivery-to-paint and 32.38 and 32.42 ms paint-to-screen.

The series ran in the late afternoon, from 16:20 to 17:07, not in the
overnight window of the reading-rule series. Peak loads during capture
were 5.17–16.71, against 3.79–4.83 for `9c594d1a`, and ten of twelve
trials were contended. The p95 values of the two builds therefore measure
different host conditions. They do not show whether the client got
slower.

Raw server stderr and the PostgreSQL log were not copied. Sanitized CSVs
for the non-retained trials are in `traces.zip` with their digests bound
by `build.json`.

The previous `9c594d1a` pair is archived as
[Mira 2](supplemental/9c594d1a/mira/2/traces.zip) and
[Theo 1](supplemental/9c594d1a/theo/1/traces.zip), beside that series'
other attempts.

These are local diagnostics. Checkpoint B requires reference hardware.
