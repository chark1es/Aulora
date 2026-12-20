# Read-state fixes on 19 December 2026

Build `c7a0b2ed` used its original inputs,
PostgreSQL 17.11 and two 1440 × 1800 Xvfb displays. The [admission
gate](../../m0b/README.md) sampled CPUs 0 and 1 and the one-minute host
load every five seconds. The limits were 1.2 busy CPUs and a load of 7
on 14 available CPUs. Each trial used a fresh database and a fresh
PostgreSQL container. Before each start the operator script waited for
the one-minute load to fall to 6.5. The gate alone decided admission.

- **Mira** completed 3/3. Median p95 was 166.764399 ms. Trial 3 was the first clean capture at 152.401928 ms.
- **Theo** completed 24/24 with no clean capture. Median p95 was 212.794214 ms. Seven runs had scheduler warnings and 17 were contended.

**No qualifying pair for this build.** The shared WSL host also ran
other projects' Rust builds and test suites during the series. Theo's
receiver contention worsened over the series: trial 1 had 3 contended
intervals, trial 12 had 32 and trial 24 had 95, with a receiver peak of
131%. The series stopped after 24 Theo attempts. A quiet or dedicated
runner is still needed for the reverse direction.

The [ledger](attempts.json) includes every attempt. Latencies include
clock uncertainty. The first complete trial without a warning, contention
or extra retries qualifies for retention in each direction. Because Theo
has none, every attempt, including Mira trial 3, is archived under
`supplemental/c7a0b2ed`. The top-level sender
directories still hold the `5ebc6ec2` pair, which is now historical.

| Sender | Trial | Gate samples | Gate seconds | Admitted load | Remote p95 (ms) | Warning / contended intervals | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/c7a0b2ed/mira/1/report.json) | 1 | 5.00 | 5.82 | 166.764399 | 7 / 0 | Warning |
| Mira | [2](supplemental/c7a0b2ed/mira/2/report.json) | 1 | 5.00 | 4.94 | 187.376452 | 3 / 2 | Contention |
| Mira | [3](supplemental/c7a0b2ed/mira/3/report.json) | 1 | 5.00 | 5.52 | 152.401928 | 0 / 0 | Retained |
| Theo | [1](supplemental/c7a0b2ed/theo/1/report.json) | 1 | 5.00 | 5.97 | 186.290809 | 5 / 3 | Contention |
| Theo | [2](supplemental/c7a0b2ed/theo/2/report.json) | 1 | 5.00 | 4.89 | 165.451569 | 3 / 0 | Warning |
| Theo | [3](supplemental/c7a0b2ed/theo/3/report.json) | 1 | 5.00 | 5.54 | 156.460704 | 2 / 0 | Warning |
| Theo | [4](supplemental/c7a0b2ed/theo/4/report.json) | 1 | 5.00 | 5.30 | 155.896982 | 2 / 0 | Warning |
| Theo | [5](supplemental/c7a0b2ed/theo/5/report.json) | 2 | 10.00 | 5.03 | 165.650070 | 2 / 1 | Contention |
| Theo | [6](supplemental/c7a0b2ed/theo/6/report.json) | 1 | 5.00 | 5.67 | 166.879366 | 4 / 0 | Warning |
| Theo | [7](supplemental/c7a0b2ed/theo/7/report.json) | 1 | 5.00 | 5.07 | 165.970030 | 6 / 1 | Contention |
| Theo | [8](supplemental/c7a0b2ed/theo/8/report.json) | 1 | 5.00 | 6.01 | 179.548356 | 9 / 0 | Warning |
| Theo | [9](supplemental/c7a0b2ed/theo/9/report.json) | 1 | 5.00 | 5.62 | 209.949671 | 28 / 9 | Contention |
| Theo | [10](supplemental/c7a0b2ed/theo/10/report.json) | 1 | 5.00 | 5.54 | 178.444921 | 9 / 1 | Contention |
| Theo | [11](supplemental/c7a0b2ed/theo/11/report.json) | 1 | 5.00 | 5.37 | 193.122904 | 12 / 3 | Contention |
| Theo | [12](supplemental/c7a0b2ed/theo/12/report.json) | 1 | 5.00 | 5.26 | 249.609375 | 46 / 32 | Contention |
| Theo | [13](supplemental/c7a0b2ed/theo/13/report.json) | 1 | 5.00 | 5.78 | 471.728211 | 21 / 143 | Contention |
| Theo | [14](supplemental/c7a0b2ed/theo/14/report.json) | 1 | 5.00 | 6.40 | 254.964679 | 41 / 39 | Contention |
| Theo | [15](supplemental/c7a0b2ed/theo/15/report.json) | 1 | 5.00 | 6.42 | 228.045690 | 48 / 29 | Contention |
| Theo | [16](supplemental/c7a0b2ed/theo/16/report.json) | 1 | 5.00 | 5.72 | 215.638756 | 16 / 13 | Contention |
| Theo | [17](supplemental/c7a0b2ed/theo/17/report.json) | 1 | 5.00 | 6.27 | 228.838672 | 41 / 17 | Contention |
| Theo | [18](supplemental/c7a0b2ed/theo/18/report.json) | 1 | 5.00 | 5.66 | 189.635361 | 7 / 6 | Contention |
| Theo | [19](supplemental/c7a0b2ed/theo/19/report.json) | 1 | 5.00 | 5.45 | 249.524301 | 39 / 41 | Contention |
| Theo | [20](supplemental/c7a0b2ed/theo/20/report.json) | 1 | 5.00 | 6.26 | 327.551464 | 52 / 67 | Contention |
| Theo | [21](supplemental/c7a0b2ed/theo/21/report.json) | 1 | 5.00 | 6.07 | 274.456664 | 48 / 66 | Contention |
| Theo | [22](supplemental/c7a0b2ed/theo/22/report.json) | 1 | 5.00 | 6.06 | 462.409946 | 34 / 142 | Contention |
| Theo | [23](supplemental/c7a0b2ed/theo/23/report.json) | 1 | 5.00 | 5.80 | 385.580589 | 32 / 130 | Contention |
| Theo | [24](supplemental/c7a0b2ed/theo/24/report.json) | 1 | 5.00 | 6.88 | 331.151275 | 11 / 95 | Contention |

Every attempt was admitted at the gate and completed. Each joined
1,000 distinct messages on both clients to painted rows and sampled
screens, used exactly 1,100 attempts for 1,000 operations with 100
dropped acknowledgements, and reported six denials and zero
unauthorized deliveries. The archive step checked every copied trace
against the digests in its `build.json`.

Strict provenance could not pass on this build. `--require-retained`
fails because there is no pair. Without it, `m0b/provenance.py` at this
build compared the top-level directories with hard-coded trees
`b4b2e311` and `20b77d12`. Those trees predate the move of the retained
pair to `5ebc6ec2`, so it also rejected this unpaired build. Build
`975142b7` replaces them with a tree record in the `5ebc6ec2` ledger
entries, bound to Git history. Because that changes an M0b input, it has
its own [registered series](retained-binding.md).

These are local diagnostics. Checkpoint B requires reference hardware.
See the [design audit](../../../mockups/rust-app/DESIGN-AUDIT.md) for
the read-state changes and the [GPUI results](../m0a/gpui.txt) for regression tests.
