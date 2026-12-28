# M0b Linux diagnostics · 17–26 December 2026

The latest [registered series](xvfb/9f0d40d0/operator.log) covers offline
message editing in client build [`9f0d40d0`](inputs.txt).
The [Ubuntu 24.04 runner](https://github.com/chark1es/Aulora/actions/runs/51924544602/job/160539401200)
denied the private mount setup before the series started. The
[Ubuntu 22.04 runner](https://github.com/chark1es/Aulora/actions/runs/51924640153/job/160539795535)
ran the unchanged [series plan](../../m0b/series.sh). All six attempts per
direction passed the quiet-host gate and failed during capture with
`ExceptionGroup`. Neither direction has a p95, median or qualifying result.

In each [Mira](supplemental/9f0d40d0/mira/1/traces.json) and
[Theo](supplemental/9f0d40d0/theo/1/traces.json) trial, each client recorded
1,000 deliveries, 1,000 distinct painted message IDs and zero Xvfb screen
samples. All six observer requests per trial were denied. The
[separate Linux diagnostic](https://github.com/chark1es/Aulora/actions/runs/51924640153/job/160539818819)
recorded 1,000 displays per client with no duplicates. That single run
does not establish presentation latency for the registered series.
The retained pair from `f7175447` remains historical.

The previous [registered series](xvfb/fe8b7570/operator.log) covers native
client build `fe8b7570`. The [Ubuntu 22.04 runner](https://github.com/chark1es/Aulora/actions/runs/51908314406/job/160487587742)
ran the unchanged [series plan](../../m0b/series.sh). All twelve trials
passed the quiet-host gate and failed during capture with `ExceptionGroup`.
Mira completed 0 of 6 attempts and Theo completed 0 of 6. Neither direction
has a p95, median or retained result for this build.

The [attempt ledger](attempts.json) includes every trial in order. The
[Mira](supplemental/fe8b7570/mira/1/traces.json) and
[Theo](supplemental/fe8b7570/theo/1/traces.json) traces show 1,000 deliveries
and distinct painted message IDs per client and six observer denials per
trial. Neither client recorded any Xvfb screen samples. The traces cannot
establish presentation latency or the cause of the missing samples.
The retained pair below is historical. Physical qualification remains open.

The [palette-test series](palette-tests.md) covers build `f7175447`,
which only changes how four read-state tests open the palette. Mira trial 1
and Theo trial 1 were clean, so each direction completed 3 of 3 attempts,
and the two form the retained pair in the top-level sender directories. No
launch failed before the gate. Strict verification passed with and
without `--require-retained` while that build was current. The `33c4896a` pair is archived under
`supplemental/33c4896a`.

The [Mark unread series](mark-unread.md) covers build `33c4896a`,
which adds Mark unread and the menu fixes that came with it. Mira trial 1
and Theo trial 1 were clean, so each direction completed 3 of 3 attempts,
and the two formed the retained pair until `f7175447`. No launch failed
before the gate. The `17d219bc` pair is archived under
`supplemental/17d219bc`.

The [capture-digest series](capture-digests.md) covers build
`17d219bc`, which closes the last provenance gaps of the narrow PR #146
re-check. It is the first series whose [operator log](xvfb/17d219bc/operator.log)
records each attempt's capture digest, which provenance checks against
the archived attempt. Mira trial 1 and Theo trial 1 were clean, so each
direction completed 3 of 3 attempts, and the two formed the retained pair
in the top-level sender directories until `33c4896a`. No launch failed
before the gate. Strict verification passed with and without
`--require-retained` while it was current. The `a24b916e` pair is archived under `supplemental/a24b916e`.

A [recorded substitution](../substitutions/vps3/README.md) ran build
`17d219bc` with the same procedure on a 4-vCPU Debian 13 VM, single-tenant as far as
visible. Every trial there
was contended, so it has no clean capture. It is kept outside this ledger
and provenance and is not Checkpoint B evidence.

The [scoped-test series](scoped-tests.md) covers build `84b9e276`, which
only scopes two M0b unit tests to the series they copy. Theo trial 2 was
clean, so Theo completed 3 of 3 attempts. Mira had no clean capture and
completed 6 of 6, so this build has no qualifying pair. No launch failed
before the gate.

The [final re-check series](final-recheck.md) covers build `a24b916e`,
the end of the final PR #146 council re-check. It was the first series
with its whole [operator log](xvfb/a24b916e/operator.log) registered,
which provenance matches to the attempts both ways. Mira trial 3 and
Theo trial 2 were the first clean captures, so each direction completed
3 of 3 attempts, and the two formed the retained pair in the top-level
sender directories until `17d219bc` archived them as Mira 3 and Theo 2.
Strict verification passed with and without `--require-retained` while
it was current. The previous `1dc6de78` pair is archived under
`supplemental/1dc6de78`.

The [late-log series](late-log.md) covers build `1dc6de78`, which
corrects how provenance admits the late 9968cb8c operator log. Mira
trial 4 and Theo trial 5 were the first clean captures, so Mira
completed 4 of 4 attempts and Theo 5 of 5, and the two formed the
retained pair until `a24b916e`.

The [operator-log series](operator-log.md) covers build `9f5ab14a`,
which only tracks operator logs and admits the 9968cb8c log. Mira
completed 3 of 3 attempts with trial 1 clean. Theo completed 6 of 6
with no clean capture, so this build has no qualifying pair. Strict
verification failed on the next transition, which `1dc6de78` fixes. The
`1d2dd34b` pair stayed in the top-level sender directories as historical
captures until `1dc6de78`.

The [second council-round series](second-council.md) covers build
`1d2dd34b`, the end of the second PR #146 council round. Trial 3 was the
first clean capture in both directions, so each completed 3 of 3
attempts and Mira trial 3 and Theo trial 3 formed the retained pair in
the top-level sender directories until `1dc6de78`. No launch failed before the gate. Strict
verification passed with and without `--require-retained` while it was
current. The previous `760470d3` pair is archived under
`supplemental/760470d3`.

The [council-round series](council.md) covers build `9968cb8c`, the
end of the PR #146 council round. Both directions completed 6 of 8
attempts, and every completed trial had warning or contended intervals,
so this build has no qualifying pair. Attempts 1 and 2 in each direction
came from an earlier launch without the staged Xvfb on `PATH`, which
failed before any gate sample. They are registered as setup failures in
`xvfb/9968cb8c` with that launch's [operator log](xvfb/9968cb8c/operator.log).
The `760470d3` pair stayed in the top-level sender directories as
historical captures until `1d2dd34b`.

The [jump-control series](jump-control.md) covers build `760470d3`,
the end of the PR #146 code rounds. It carries the 20 December
reading-rule fixes and the 21 December jump-control fixes. The owner had
deferred M0b from `e2e2a8f2` to this point, so no series ran on the
builds in between. Both directions completed 6/6. Trials 1–5 in each
direction were contended, and trial 6 was the first clean capture in
both, so Mira trial 6 and Theo trial 6 formed a new retained pair in the
top-level sender directories until `1d2dd34b`, and are now archived under
`supplemental/760470d3`. The previous `9c594d1a` pair is archived
under `supplemental/9c594d1a`.

The [reading-rule series](reading-rule.md) covers build `9c594d1a`,
which carries the paint-based reading rule and the retained-pair merge
fix. Mira completed 2/3 and Theo 3/3. Mira trial 1 was rejected as
`HostBusy`. Every completed trial was clean, so Mira trial 2 and Theo
trial 1 formed the retained pair until `760470d3`.
Strict verification passed with and without `--require-retained` at the time. The
previous `5ebc6ec2` pair is archived under `supplemental/5ebc6ec2`.

The [retained-binding series](retained-binding.md) covers build `975142b7`.
That build only replaces the hard-coded historical-pair trees in
[provenance](../../m0b/provenance.py) with a tree record in the
[ledger](attempts.json). Mira and Theo each completed 5/6 with no clean
run, so this build has no qualifying pair. Strict verification passes
without `--require-retained` and fails with it.
Use the [path-independent build procedure](../../m0b/README.md) for strict verification.

The [read-state series](read-state.md) covers build `c7a0b2ed`. Mira
completed 3/3 and qualified trial 3. Theo completed 24/24 with no clean
run. The [ledger](attempts.json) records all 27 attempts.

The [visible-arrivals series](visible-arrivals.md) covers build `5ebc6ec2`.
Its pair was retained until `9c594d1a` and is now archived.

An [earlier series](live-reading.md) covers build `da2906fa`.
Mira completed 3/4 and retained trial 4. Theo completed 16/18 with no
clean run. The [ledger](attempts.json) records all 22 attempts on that build.

## Full admission window on 18 December

Build `0a6990d2` used the previous inputs,
PostgreSQL 17.11 and two 1440 × 1800 Xvfb displays. The
[gate](../../m0b/README.md) sampled CPUs 0 and 1 and the one-minute host
load every five seconds. Available capacity was 14 CPUs, with a load
limit of 7. Every attempt used the full 160 seconds. No sample met both
limits. Each direction completed 0/3, with no median or retained p95.
The [ledger](attempts.json) includes all six attempts.

| Sender | Trial | Samples | Elapsed (s) | Minimum load | Outcome |
| --- | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/0a6990d2/mira/1/gate.json) | 31 | 160.00 | 17.493 | HostBusy |
| Theo | [1](supplemental/0a6990d2/theo/1/gate.json) | 31 | 160.00 | 16.448 | HostBusy |
| Mira | [2](supplemental/0a6990d2/mira/2/gate.json) | 31 | 160.00 | 14.195 | HostBusy |
| Theo | [2](supplemental/0a6990d2/theo/2/gate.json) | 31 | 160.00 | 12.119 | HostBusy |
| Mira | [3](supplemental/0a6990d2/mira/3/gate.json) | 31 | 160.00 | 12.087 | HostBusy |
| Theo | [3](supplemental/0a6990d2/theo/3/gate.json) | 31 | 160.00 | 9.801 | HostBusy |

In the scripted GPUI [reading view](../../../mockups/rust-app/shots/gpui-m0b-unread.png),
three arrivals leave the scroll position unchanged. The
[New divider](../../../mockups/rust-app/shots/gpui-m0b-divider.png)
marks the first arrival when scrolling toward the latest messages.

### CI-style checks with the taller viewport

The same build ran twice with Mira sending and no admission gate. Each
client joined all 1,000 distinct operations to visible rows and sampled
frames in both runs. Neither run overflowed. These checks are separate
from registered quiet-host selection.

- [First capture](xvfb/0a6990d2/1/traces.zip) failed clock calibration.
  Mira's selected probes 74 and 75 were 1.20298744 seconds apart, over
  the 1.2-second maximum. No latency estimate was accepted.
- The [second capture](xvfb/0a6990d2/2/traces.zip) completed with zero
  duplicate displays and zero unauthorized deliveries. The
  [report](xvfb/0a6990d2/2/report.json) records a diagnostic p95 of
  916.349191 ms including error. All 199 scheduler intervals were
  contended and there were five extra retries. No result was retained.

## Earlier whole-host admission on 18 December

Build `1e5f7a39` used the previous inputs,
PostgreSQL 17.11 and two private Xvfb displays. The earlier gate
required at most 1.2 busy CPUs across CPUs 0 and 1 in a five-second
sample within 160 seconds. At the end of each sample, a one-minute load
above 0.5 per logical CPU vetoed the run immediately. This host has 14
logical CPUs, so the load limit was 7. The in-run limits are unchanged.

| Sender | Trial | Busy CPUs | Host load | Result |
| --- | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/1e5f7a39/mira/1/gate.json) | 1.632 | 24.357 | HostBusy |
| Theo | [1](supplemental/1e5f7a39/theo/1/gate.json) | 1.638 | 23.287 | HostBusy |
| Mira | [2](supplemental/1e5f7a39/mira/2/gate.json) | 1.705 | 22.640 | HostBusy |
| Theo | [2](supplemental/1e5f7a39/theo/2/gate.json) | 1.783 | 22.108 | HostBusy |
| Mira | [3](supplemental/1e5f7a39/mira/3/gate.json) | 1.830 | 21.576 | HostBusy |
| Theo | [3](supplemental/1e5f7a39/theo/3/gate.json) | 1.896 | 21.290 | HostBusy |

The [ledger](attempts.json) records 0/3 completed in each direction.
All six stopped at their first sample before sending. Neither direction
has a median p95 or a retained capture. An earlier launch timed out
waiting for the GPUI test lock before registration, build or sampling.

**A quiet-host control on a dedicated runner is still needed.** Compare
the same workload before and after moving journal work to `spawn_blocking`.
Sender entry-to-wire jitter was 4.8–19.7 ms versus 0.4–0.7 ms previously.
The shared host cannot rule out a small cost from that dispatch. Keep the
same admission, scheduler, retry and latency limits for both builds.

## Reproducing the missing presentation

The old harness waited for delivery and Ack counts and the observer's
fixed delay. None guaranteed a sampled frame. Truncating the
[receiver trace](supplemental/92449f9e/mira/7/traces.zip) immediately before the first
`screen,1,1,1005` record leaves 1,000 deliveries and inserts. The last
row, `m0b-v12-1000`, has a visible callback on frame 1005. The reducer
rejects that prefix with `missing presentations 1`. Restoring the sample
completes all 1,000 joins. This reproduces a harness race. The original
CI run lacks the trace needed to establish which stage was missing.

The harness now waits up to eight seconds for both clients' complete
ID-to-screen joins before the final clock probes. CI keeps sanitized CSVs
on failure for seven days. Compare delivery, insertion, visible row, paint
and screen records by ID and frame to locate a gap. The reducer still
requires exact coverage, unique inserts and ordered deliveries.

### Old-epoch replay with two GPUI windows

A separate correctness check used the same binaries, fresh PostgreSQL
and TLS ingress. Start Theo on an empty stream, then start Mira with
the first three fixture IDs as queued entries at epoch 1, each body
equal to its ID. Leave the workload start flag unset. The [wire events](retry/wire.csv)
show Expired, Check, Absent, a new-epoch Send and Ack for each original
ID. PostgreSQL held exactly those three operations in order.

The [Mira trace](retry/mira.csv) records insertion on restore and again
when the initial snapshot rebuilt the list. All three rows first appeared
together on frame 4. [Theo](retry/theo.csv) first showed them on frames
5, 8 and 9. Both clients received each ID once and each visible callback
joins to a paint and a sampled screen. These trace excerpts omit probes
and scheduler counters. This restart case is separate from the 1,000-send
workload, which requires exactly one insertion per ID.

## A second way to miss a presentation

A local run under heavy CPU load also found a real gap **before paint**.
In [attempt 2](overload/2.zip), Theo received 98 IDs in order and inserted
each once. Frame 11 ended at ID 27. Between paints 11 and 12 the UI
inserted IDs 28–37. The next visible tail held nine rows, IDs 29–37.
ID 28 never got a visible callback in the trace. Waiting longer for the
last screen sample cannot repair a row already scrolled out of view.

To check the trace, inspect `theo.csv` in the archive. Match each
`delivery` ID to an `insert`, then to a `visible` ID in a frame with both
`paint` and `screen`. There are 97 such joins. The [live view](../../crates/ui-gpui/src/chat/live.rs)
drains pending updates in one poll and scrolls to the end on insertion.
The trace shows the burst crossing a viewport boundary. It does not
establish the cause of the original CI failure. Preserve the strict join
and test burst handling separately from the capture barrier.

### CI-style checks outside the quiet-host series

These Mira → Theo attempts on `c10202f4` used the same binaries as
`1e5f7a39`. They bypass admission as CI does. They never enter the
quiet-host selection or median. The archives contain the available
sanitized CSVs and Cargo manifests. No raw stderr or profiles are included.

| Attempt | Temporary profile | Outcome |
| --- | --- | --- |
| [1](overload/1.zip) | Disk | Outbox full at entry 112. Theo logged 96 deliveries and 69 presentation joins. |
| [2](overload/2.zip) | Disk | Outbox full at entry 111. Theo logged 98 deliveries and 97 joins. |
| [3](overload/3.zip) | Memory | Observer calibration failed before sends. Consecutive selected probes were 1.285 seconds apart. |
| [4](overload/4.zip) | Memory | Interrupted by SIGTERM before the first proxy attempt. No client traces survived. |
| [5](overload/5.zip) | Disk | Outbox full at entry 214. All 202 Mira and 204 Theo deliveries joined to painted, sampled frames before shutdown. |

None completed locally. The 32-entry outbox, clock checks and presentation
requirements stayed in force. The
[Ubuntu CI job for this revision](https://github.com/chark1es/Aulora/actions/runs/50284962235/job/155100484909)
completed the standard diagnostic and checked local binary hashes.
The archive was verified strictly. The local capture used non-strict
contention checks and recorded `warned: true` and `retained: null`.
Each subscriber had 1,000 deliveries and 1,000 displays. There were zero
duplicate displays and zero unauthorized deliveries. Remote p95 including
clock error was 68.325959 ms. This verifies coverage for that run only.
It cannot substitute for the dedicated quiet-host control.

## Previous diagnostics on the pinned client CPUs

Build `e2301698` ran on WSL2 with Docker Desktop, PostgreSQL 17.11
and two private Xvfb displays. The [gate](../../m0b/quiet.py) sums busy
fractions on CPUs 0 and 1 from the same CPU tick counters. The limit
remained 1.2 busy CPUs over five seconds within 160 seconds. The
[ledger](attempts.json) records all attempts in each direction.

| Sender | Trial | Gate samples | Minimum busy CPUs | Gate seconds | Remote p95 and outcome |
| --- | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/e2301698/mira/1/gate.json) | 14 | 1.069 | 70.03 | 309.198309 ms, contended |
| Mira | [2](supplemental/e2301698/mira/2/gate.json) | 1 | 1.002 | 5.00 | 206.309403 ms, contended |
| Mira | [3](supplemental/e2301698/mira/3/gate.json) | 1 | 0.666 | 5.00 | 197.368710 ms, contended |
| Theo | [1](supplemental/e2301698/theo/1/gate.json) | 12 | 0.870 | 60.02 | 190.826023 ms, contended |
| Theo | [2](supplemental/e2301698/theo/2/gate.json) | 2 | 1.125 | 10.00 | 264.969053 ms, contended |
| Theo | [3](supplemental/e2301698/theo/3/gate.json) | 3 | 1.142 | 15.00 | 304.315379 ms, contended |

- **Mira** completed 3/3 with a median p95 of 206.309403 ms and no qualifying trial.
- **Theo** completed 3/3 with a median p95 of 264.969053 ms and no qualifying trial.

All six trials passed the gate. Each delivered and displayed 1,000
messages per client without duplicates, with 1,100 attempts including
100 deliberately dropped acknowledgements. All six exceeded the
receiver or display contention budget. No pair qualified. We stopped
after three trials each way on this shared host. The earlier retained
pair below remains historical. Each trial directory includes a report,
build manifest and compressed CSV traces.

These diagnostics require a dedicated or quiet runner for meaningful
latency comparisons. They do not qualify Checkpoint B.

## Previous whole-host gate

Build `c8d02385` completed **0 of 3 in each direction**.
All six attempts timed out before sending any messages. Neither direction
has a median p95 or a retained result. The [ledger](attempts.json) records
every attempt, including three preliminary timeouts. No trials were discarded.

The [registered procedure](../../server/README.md#trial-registration-and-backend-traces)
requires a five-second sample at or below 1.2 busy CPUs within 160 seconds.
The [harness](../../m0b/quiet.py) starts two Xvfb displays in private mount
namespaces and pins Docker and psql clients to CPUs 0 and 1. Docker uses
GOMAXPROCS=1. The gate runs after the locked build. Each link below gives
all samples, elapsed time and configuration. The minimum is the lowest
recorded CPU estimate. Build `311bb211` stopped after one preliminary Mira
attempt. The reverse trial was skipped. Build `3650b9c8` stopped after one
attempt each way to correct the timeout recorder. We skipped the remaining
two trials per direction on that build and restarted both series.

For Mira on `3650b9c8`, 117.86 s is the time of the final sample.
A delay while saving it left the timeout duration unrecorded.
The [original file timestamps](supplemental/3650b9c8/mira/1/window.json)
span 177.89 s from creation to last write. Only this historical timeout
uses filesystem evidence. The corrected recorder saves both the last
sample time and elapsed time when the loop exits. No threshold changed.

The previous harness stopped when another five-second sample would exceed the budget.
Host stalls delayed some reads and writes well beyond 160 seconds. One
estimate even exceeded the machine's 14 logical CPUs because the CPU
counters and elapsed time were read separately. Treat these as gate
diagnostics only. No late sample admitted a trial.

| Build | Direction | Attempt | Samples | Minimum busy CPUs | Elapsed (s) | Outcome |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `311bb211` | Mira → Theo | [1](supplemental/311bb211/mira/1/gate.json) | 31 | 11.745 | 155.38 | Gate timeout |
| `3650b9c8` | Mira → Theo | [1](supplemental/3650b9c8/mira/1/gate.json) | 16 | 9.681 | 117.86 | Gate timeout |
| `3650b9c8` | Theo → Mira | [1](supplemental/3650b9c8/theo/1/gate.json) | 31 | 12.736 | 155.13 | Gate timeout |
| `c8d02385` | Mira → Theo | [1](supplemental/c8d02385/mira/1/gate.json) | 13 | 7.155 | 330.93 | Gate timeout |
| `c8d02385` | Mira → Theo | [2](supplemental/c8d02385/mira/2/gate.json) | 10 | 11.116 | 800.32 | Gate timeout |
| `c8d02385` | Mira → Theo | [3](supplemental/c8d02385/mira/3/gate.json) | 31 | 11.484 | 155.11 | Gate timeout |
| `c8d02385` | Theo → Mira | [1](supplemental/c8d02385/theo/1/gate.json) | 11 | 9.922 | 1709.04 | Gate timeout |
| `c8d02385` | Theo → Mira | [2](supplemental/c8d02385/theo/2/gate.json) | 31 | 10.761 | 155.10 | Gate timeout |
| `c8d02385` | Theo → Mira | [3](supplemental/c8d02385/theo/3/gate.json) | 31 | 10.447 | 155.39 | Gate timeout |

## Historical best-case, quiet-host diagnostics

The retained captures below are historical. Across **all** completed
trials at `92449f9e`, the median remote p95 was **107.326653 ms** for
Mira → Theo and **107.869635 ms** for Theo → Mira. The first clean
captures measured 91.472427 ms and 111.101155 ms respectively. The
contention gate and first-clean selection rule changed together in
`10b4e6c8`. That preliminary series had median p95 values of 111.739092
and 142.337122 ms respectively. The extra-retry exclusion followed in
`92449f9e`, and the external quiet-host screen started at trial 7.
These changes prevent attributing differences to any one of them.

Build `92449f9eab01c4d72235c5b5a33a6fa7b825bc29` used Rust 1.100.0 debug, Docker Desktop,
PostgreSQL 17.11, Python 3.12 and two 1440 × 900 Xvfb screens on one
Linux machine. These local diagnostics do not qualify Checkpoint B.

### Historical registered trials

The [selection rule](../../server/README.md#trial-registration-and-backend-traces)
and [implementation](../../m0b/attempts.py) predate the final series.
Select the first complete run in each direction with working instrumentation,
no warnings or flags and exactly 1,100 attempts. Count every failure.
The [ledger](attempts.json) includes the full distribution. Each excluded trial in the new series has a
`traces.zip` containing its sanitized CSV files. SHA-256 in `build.json`
covers the uncompressed files. We checked every member after compression.
Remote paint includes clock uncertainty and four-millisecond screen sampling.

- **Mira → Theo** completed 7/7 (100.0%). Retained trial 7. Completed p95 values in order were 163.807540, 130.770441, 113.396589, 107.326653, 99.013309, 98.096845, 91.472427 ms.
- **Theo → Mira** completed 9/9 (100.0%). Retained trial 9. Completed p95 values in order were 139.918086, 124.505729, 112.620447, 103.624727, 107.869635, 93.460627, 86.395511, 92.606484, 111.101155 ms.

| Direction | Trial | Commands | Remote p95 (ms) | Peak thread wait (ms) | Largest commit gap (ms) | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Mira → Theo | [1](supplemental/92449f9e/mira/1/report.json) | 1102 | 163.807540 | 98.882 | 124.849 | Contended + extra retry |
| Mira → Theo | [2](supplemental/92449f9e/mira/2/report.json) | 1100 | 130.770441 | 42.606 | 111.716 | Contended |
| Mira → Theo | [3](supplemental/92449f9e/mira/3/report.json) | 1100 | 113.396589 | 33.213 | 117.883 | Warning |
| Mira → Theo | [4](supplemental/92449f9e/mira/4/report.json) | 1101 | 107.326653 | 105.222 | 116.178 | Contended + extra retry |
| Mira → Theo | [5](supplemental/92449f9e/mira/5/report.json) | 1100 | 99.013309 | 29.558 | 116.298 | Warning |
| Mira → Theo | [6](supplemental/92449f9e/mira/6/report.json) | 1100 | 98.096845 | 18.971 | 163.065 | Warning |
| Mira → Theo | [7](supplemental/92449f9e/mira/7/report.json) | 1100 | 91.472427 | 6.814 | 111.066 | Retained |
| Theo → Mira | [1](supplemental/92449f9e/theo/1/report.json) | 1101 | 139.918086 | 58.910 | 142.680 | Contended + extra retry |
| Theo → Mira | [2](supplemental/92449f9e/theo/2/report.json) | 1100 | 124.505729 | 118.221 | 137.787 | Contended |
| Theo → Mira | [3](supplemental/92449f9e/theo/3/report.json) | 1100 | 112.620447 | 106.418 | 128.612 | Contended |
| Theo → Mira | [4](supplemental/92449f9e/theo/4/report.json) | 1100 | 103.624727 | 22.401 | 117.625 | Warning |
| Theo → Mira | [5](supplemental/92449f9e/theo/5/report.json) | 1100 | 107.869635 | 58.698 | 117.417 | Contended |
| Theo → Mira | [6](supplemental/92449f9e/theo/6/report.json) | 1100 | 93.460627 | 19.858 | 106.312 | Warning |
| Theo → Mira | [7](supplemental/92449f9e/theo/7/report.json) | 1100 | 86.395511 | 42.251 | 113.712 | Contended |
| Theo → Mira | [8](supplemental/92449f9e/theo/8/report.json) | 1100 | 92.606484 | 52.943 | 124.850 | Contended |
| Theo → Mira | [9](supplemental/92449f9e/theo/9/report.json) | 1100 | 111.101155 | 12.986 | 153.257 | Retained |

| Retained trace | Send span | Send intervals | Max combined error | Delivery to paint p95 | Paint to screen p95 | Over 200 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Mira → Theo](supplemental/92449f9e/mira/7/traces.zip) | 99.900266 s | 98.976–101.129 ms | 0.100119 ms | 38.824 ms | 21.350 ms | 0 |
| [Theo → Mira](supplemental/92449f9e/theo/9/traces.zip) | 99.899901 s | 89.309–109.173 ms | 0.104575 ms | 50.169 ms | 27.713 ms | 20 |

## Stall investigation

The interrupted Theo → Mira capture at `2a2ec627`
([proxy log](supplemental/interrupted/proxy.csv)) contains only the
[build manifest](supplemental/interrupted/cargo.json) and three traces produced by
that attempt. The old directory also held unrelated observer, commit,
database and display files left by an earlier attempt. We excluded them.
The last Ack before the gap was for ID 192. Delivery stalled, the sender
filled its 32-entry outbox and the proxy rejected legitimate retries.
When traffic resumed, sequence 194 went to ID 218. Neither the original
server nor database logs survived. The proxy and retry bugs explain the
failed recovery, but the initial stall remains unexplained.

The preliminary series and trials 1–3 used PRoot to supply xkbcomp
to Xvfb. From trial 4 each Xvfb ran directly with the same xkbcomp in
a private mount namespace. From trial 7 the harness waited for a quieter
host (at most 1.2 busy CPUs averaged over five seconds, with a 160-second
limit). Docker and psql clients were limited to logical CPUs 0 and 1
and the Docker CLI used GOMAXPROCS=1. Desktops, Xvfb and the application
server kept their default affinity. Host activity changed during the
series, so comparisons between these groups cannot isolate a cause.

None of the 16 complete final trials reproduced a 10.6-second stall.
The longest adjacent gaps were 163.065 ms for server commit lines,
163.041 ms for first committed Acks and 202.936 ms for receiver deliveries.
Postgres logged five checkpoint starts, no lock waits and a maximum
statement duration of 73.949 ms at a 10 ms logging threshold. Activity
samples included WAL synchronization and checkpoint write delays.
The traces cover 54,128 server thread and 30,645 Postgres process
observations. No non-commit server stderr appeared. These short local
runs cannot establish a population rate or assign the original pause to
Docker Desktop, Postgres or the server.

The retained reverse run has 20 [samples over 200 ms](supplemental/92449f9e/theo/9/traces.zip),
IDs 69–85 and 185–187. ID 72 took 468.852 ms including uncertainty.
Its [receiver stages](supplemental/92449f9e/theo/9/traces.zip) account for 279.995 ms from
delivery to paint and 96.878 ms from paint to screen. Peak per-thread
wait in the arrival interval was only 5.938 ms. Passing the scheduler
screen does not bound individual display latency.

Three preliminary runs at `10b4e6c8` preceded the process launcher
cleanup and the explicit extra-retry exclusion. They are outside selection.

| Direction | Trial | Commands | Remote p95 (ms) | Peak thread wait (ms) | Largest commit gap (ms) | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Mira → Theo | [1](supplemental/10b4e6c8/mira/1/report.json) | 1100 | 93.249834 | 31.461 | 111.274 | Warning |
| Mira → Theo | [2](supplemental/10b4e6c8/mira/2/report.json) | 1101 | 130.228349 | 66.964 | 120.765 | Contended + extra retry |
| Theo → Mira | [1](supplemental/10b4e6c8/theo/1/report.json) | 1101 | 142.337122 | 59.116 | 186.086 | Contended + extra retry |

## Historical trials under the superseded aggregate gate

The [Linux sampler](../../server/README.md#receiver-cpu-contention) now
uses 500 ms sleeps. Each path peak is the largest sum of receiver and Xvfb
thread waits divided by elapsed time in the same interval. The individual
peaks can occur at different times. We repeated warnings (aggregate ≥5%)
and failures (aggregate >10% or any thread >5%) with a fresh database.
The table includes excluded attempts. The previous pair is archived at `a6066352`. The first pair ran at `738425de`. We repeated both directions
after refactoring the summary to compute each severity count once.
Passing this screen cannot establish contention-free performance.

| Direction | Attempt | Path peak | Receiver peak | Xvfb peak | Remote paint p95 | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Mira → Theo | 1 | 6.818% | 2.607% | 1.732% | 74.535324 ms | Warning |
| Mira → Theo | 2 | 3.202% | 1.090% | 1.256% | 101.472950 ms | Retained |
| Theo → Mira | 1 | 3.604% | 1.858% | 1.703% | 80.357076 ms | Superseded |
| Theo → Mira | 2 | 14.892% | 3.048% | 5.695% | 98.861571 ms | Flagged |
| Theo → Mira | 3 | 3.245% | 0.629% | 1.734% | 9627.136062 ms | Partial, timed out |
| Theo → Mira | 4 | 31.341% | 8.070% | 7.545% | 123.932243 ms | Flagged |
| Theo → Mira | 5 | 21.972% | 5.579% | 3.673% | 101.976693 ms | Flagged |
| Theo → Mira | 6 | 7.731% | 2.451% | 3.793% | 91.910495 ms | Warning |
| Theo → Mira | 7 | 13.804% | 3.753% | 2.817% | 88.907877 ms | Flagged |
| Theo → Mira | 8 | 10.008% | 5.109% | 3.387% | 98.237431 ms | Flagged |
| Theo → Mira | 9 | 4.058% | 1.639% | 0.875% | 76.907465 ms | Retained |

Theo → Mira attempt 3 timed out before the 500-commit milestone. The
sender logged repeated disconnects. Only 203 of 224 attempted entries reached a
sampled receiver frame. For this attempt alone, the reported p95 uses just
those 203 matches with clock uncertainty. The peaks cover the 115 intervals
from first delivery through the last observed display. The full 1,000-message
p95 is unavailable. The low receiver waits do not explain the interruption.

## What the previous captures show

At `5779f62d`, 24 of 135 Theo → Mira intervals exceeded 10% aggregate.
The peak was 35.06% although the busiest single thread reached only 9.51%.
Grouping deliveries by peak thread wait in their arrival interval, nearest-rank
p95 including error was 184.306 ms at ≥5% (128 messages) versus 120.765 ms
below 2% (762 messages). The full run measured 141.148 ms. This association
motivated the old limits. It does not establish causation.

Mira → Theo reached 17.81% aggregate in one interval. Its rise from about
85 ms on earlier builds to **112.449 ms** remains unexplained. All seven
samples above 200 ms (981–983 and 985–988, within IDs 981–990) arrived
in intervals with peak thread wait ≤0.66% and aggregate wait below 2%.
The sampler cannot explain that tail. The new local runs do not resolve
it. Reference-hardware measurements remain required.

## Supplemental controlled contention

The [Theo → Mira stress capture](supplemental/contended/report.json)
predates this gate. It used the previous pair’s binaries at `ab0bbed6`,
Xvfb setup and send cadence. Only Mira’s GPUI thread was pinned to logical CPU 11
for 22 seconds, sharing it with four GPUI test threads. The load came
from a separate build of the Linux GPUI library tests at `1315a421`,
run with `--test-threads=4` on that CPU. The receiver’s original affinity
was restored and the test workload stopped at the end of the window.

The [proxy log](supplemental/contended/proxy.csv) brackets the affinity
changes at Host monotonic times 168919769054944 and 168941770129258 ns.
The UI thread’s runnable wait rose from 17,886,031 to 15,930,101,768 ns.
Grouping the [latencies](supplemental/contended/latency.csv) by first
committed acknowledgement gives these results, including clock error.

| Window | IDs | Remote paint p95 | Over 200 ms |
| --- | --- | ---: | ---: |
| Before | 1–291 | 92.061319 ms | 0 |
| Shared CPU | 292–511 | 370.328605 ms | 188 |
| After | 512–1000 | 117.454257 ms | 6 |
| Full run | 1–1000 | 306.504144 ms | 194 |

The [receiver log](supplemental/contended/mira.csv) covers 38–39 receiver
threads and one Xvfb thread. Total wait was 16.389 s. The receiver peak
was 74.655% and the Xvfb peak was 1.754%. The longest sampling interval
was 754.015 ms. **30 of 134 intervals exceeded 10%.** The diagnostic set
`contended` to true and strict provenance rejected it. The six later misses
at IDs 963–968 share an [interval](supplemental/contended/stages.csv) with
less than 0.1% peak runnable wait. The sampler cannot explain those delays.

### Other excluded diagnostics

Three attempts at Theo → Mira without injected load overlapped unrelated
CPU activity. Strict verification rejected all three. These three attempts also predate the new gate.

| Attempt | Remote paint p95 | Receiver peak | Xvfb peak |
| --- | ---: | ---: | ---: |
| 1 | 270.153 ms | 40.569% | 29.124% |
| 2 | 190.304 ms | 15.123% | 20.607% |
| 3 | 394.205 ms | 89.084% | 32.443% |

## Superseded runs and diagnosis

The previous isolated captures on `cf93fca5` measured 92.358135 ms from
Mira to Theo and 79.034526 ms from Theo to Mira. The next pair on
`014660fe` measured 86.608975 ms and 85.157958 ms after the uncertain-save
fix. Neither pair included scheduler samples. The UI-only sampler on
`f16ebbc4` recorded 82.698714 ms and 97.685919 ms respectively. Those
runs cannot establish wait on raster workers or Xvfb.

Two earlier Mira → Theo runs used `0998fa8e`. The first
measured **419.962106 ms** and the repeat archived in `6cf5ed99` measured
**458.705064 ms**. The reverse direction measured 108.427384 ms.
The first run was available locally for analysis. Only the repeat is in Git.

| Mira → Theo p95 | Entry to first proxy attempt | Entry to first committed Ack | Ack to delivery | Delivery to screen |
| --- | ---: | ---: | ---: | ---: |
| First run | 8.293 ms | 36.931 ms | 29.675 ms | 366.350 ms |
| Repeat | 23.394 ms | 57.819 ms | 36.536 ms | 384.111 ms |
| `cf93fca5` | 17.284 ms | 24.703 ms | 9.769 ms | 60.310 ms |
| `014660fe` | 13.180 ms | 21.008 ms | 9.247 ms | 58.241 ms |

These are independent percentiles. The proxy timestamps the first Ack
after commit. The server trace records sequence numbers without commit
times. The slowest entry to delivery in the two superseded runs took
145.156 ms and 178.337 ms respectively. In the repeat, Theo logged deliveries 553–555 before the
UI inserted 552. Its first sampled frame, 556, arrived 715.347 ms after
delivery. The old traces lack a separate paint timestamp.

The delays came in bursts. All 221 misses in the first run fell between
IDs 312 and 559. The repeat's 327 misses started at 504, with long runs
around 549–764 and 895–1000. Both desktops slowed together. During the
last 100 sends of the repeat, the p95 interval between screen transitions
reached 338 ms on Mira and 327 ms on Theo. There was no fixed retry cadence.

A path-limited bisect from `fd9297d3` (100.296 ms, archived in `56a4b36c`)
to `1315a421` left only `0998fa8e`. The desktop and server hashes
matched between `0998fa8e` and `1315a421`. The driver requires each
enqueue to return `Synced`, so an uncertain save would have stopped the run.
The outbox tests check immediate sends after a healthy save and the
normal 20 ms polling interval while the writer retries an uncertain save.

On `1315a421`, overlapping GPUI suites reproduced 504.191 ms with about
12 seconds of CPU run-queue wait on each desktop's main thread. A repeat
with lighter load measured 124.767 ms on the same binaries. To test the
direction, we pinned only the receiving UI thread in Theo → Mira to a
CPU shared with four GPUI test threads for 22 seconds. Its Linux
`schedstat` wait increased by 15.449 seconds. Remote paint p95 went from
78.296 ms (IDs 1–230) to 289.460 ms (234–454) and back to 79.952 ms
(460–1000). All 99 misses fell inside the contention window. The complete
stress run measured 227.035 ms. These local experiments are excluded from
the final pair.

CPU contention can starve the software-rendered UI in either direction.
The original traces establish the receiver backlog but cannot identify
which other host workload was active. Linux diagnostics now take an
exclusive lock on the GPUI crate directory before capture. Visual tests
share the lock for the test process lifetime. Keep other CPU-intensive
jobs off the host during capture, including tests from other checkouts.
The writer retains its I/O retry backoff. A pending save no longer delays
the next worker tick after confirmation.

An older unarchived run on `03211b69` reportedly measured 212.17 ms
during qualification tests. Its traces remain unverifiable.

## Correctness and provenance of the historical pair at `f7175447`

In each direction the proxy dropped 100 first acknowledgements and
verified every retry against its original command. The 1,100 attempts
produced 1,000 distinct operations and rows, with 1,000 unique deliveries
and displays per subscriber. Six observer denials yielded no channel data.
After each capture, a fresh connection resumed at 999, rejected a negative
cursor and denied live access and replay after grant revocation.

The retained `f7175447` [Mira manifest](mira/build.json) and [Theo manifest](theo/build.json)
bind the sanitized evidence to the same Cargo executable digests. The
`f7175447` ledger entries record both directories' Git trees. Verification
requires HEAD to hold those trees. With full history every change to
either directory must fall within the single span in which `f7175447`
was current. The [runbook](../../m0b/README.md) describes the rule. Run
`python -B m0b/provenance.py --build --verify --strict` from rust/ on the capture
host with full Git history to verify the traces and executables. Adding
`--require-retained` passed when `f7175447` was current. It fails on
both `fe8b7570` and `9f0d40d0` because neither direction produced a
qualifying capture.
These are local diagnostics, so a dedicated runner is still needed for
Checkpoint B.
See the [runbook](../../server/README.md) for capture and reference checks.
