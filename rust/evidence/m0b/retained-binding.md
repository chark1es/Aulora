# Retained-pair binding on 19 December 2026

Build [`975142b7`](current.txt) changes only the
[provenance check](../../m0b/provenance.py) and its tests, so the
[recorded inputs](inputs.txt) differ from `c7a0b2ed` only in `m0b`. Both
Cargo executables have the same SHA-256 digests as on `c7a0b2ed`.

## The binding

Strict verification used to compare the top-level `mira` and `theo`
directories with two hard-coded Git trees. Those trees had been set
before the pair moved from `92449f9e` to `5ebc6ec2` in `e8180cf6`, so every later
build without its own pair failed with `historical pair changed`.

The paired build's `mira` and `theo` entries in the [ledger](attempts.json)
now record each directory's tree under `tree`. For `5ebc6ec2` these are
`d95fc53f` and `dab4e79c`. No other build may carry a tree record.
Verification requires HEAD to hold exactly the recorded trees. With full
history it also requires that the paired build became current in
`current.txt` exactly once. The last commit to change either directory
must lie within that span, here `e8180cf6`. Editing the retained pair after its build is
superseded fails, even if the edit also updates the record or names the
paired build in `current.txt` again. The
[runbook](../../m0b/README.md) explains how to record trees for a new pair.

## Registered series

Each trial used a fresh database and a fresh PostgreSQL 17.11 container
with slow-statement, checkpoint and lock logging. There were two 1440 × 1800
Xvfb displays. The [admission gate](../../m0b/README.md) limits were 1.2
busy CPUs on CPUs 0 and 1 and a one-minute load of 7 on 14 CPUs. Before
each start the operator script waited up to 30 minutes for the load to fall
to 6.5. The gate alone decided admission.

The bound was fixed before the first trial. Senders alternated until each
direction had three attempts. A direction without a clean capture
continued to at most six attempts. Both directions reached six, so the
series stopped there.

- **Mira** completed 5/6 with a median p95 of 328.796146 ms and no clean capture.
- **Theo** completed 5/6 with a median p95 of 255.008642 ms and no clean capture.

**No qualifying pair for this build.** Other workloads on the shared WSL
host kept the load near the limit. Nine of the ten completed trials
exceeded the receiver contention limit. Theo trial 3 had scheduler warnings.
Before Theo trial 6 the load stayed above 6.5 for the full 30-minute wait.
The gate then sampled loads of 29.4–32.6 and rejected it as `HostBusy` after
160 seconds. A dedicated runner is still needed to qualify M0b latency.

| Sender | Trial | Gate samples | Gate seconds | Admitted load | Remote p95 (ms) | Warning / contended intervals | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](supplemental/975142b7/mira/1/report.json) | 1 | 5.00 | 5.96 | 328.429349 | 41 / 132 | Contention |
| Theo | [1](supplemental/975142b7/theo/1/report.json) | 3 | 15.00 | 5.81 | 255.008642 | 44 / 64 | Contention |
| Mira | [2](supplemental/975142b7/mira/2/report.json) | 1 | 5.00 | 6.77 | 324.049936 | 38 / 91 | Contention, 7 extra retries |
| Theo | [2](supplemental/975142b7/theo/2/report.json) | 1 | 5.00 | 6.44 | 295.299905 | 47 / 115 | Contention |
| Mira | [3](supplemental/975142b7/mira/3/report.json) | 1 | 5.00 | 6.26 | 398.964548 | 31 / 126 | Contention |
| Theo | [3](supplemental/975142b7/theo/3/report.json) | 1 | 5.00 | 5.55 | 155.523037 | 3 / 0 | Warning |
| Mira | [4](supplemental/975142b7/mira/4/report.json) | 1 | 5.00 | 6.91 | 328.796146 | 41 / 157 | Contention |
| Theo | [4](supplemental/975142b7/theo/4/report.json) | 1 | 5.00 | 6.28 | 216.088480 | 21 / 27 | Contention |
| Mira | [5](supplemental/975142b7/mira/5/traces.zip) | 1 | 5.00 | 6.20 | — | — | Instrumentation not ready |
| Theo | [5](supplemental/975142b7/theo/5/report.json) | 1 | 5.00 | 5.82 | 310.314092 | 49 / 56 | Contention |
| Mira | [6](supplemental/975142b7/mira/6/report.json) | 3 | 15.00 | 6.17 | 433.190128 | 50 / 59 | Contention |
| Theo | [6](supplemental/975142b7/theo/6/gate.json) | 31 | 160.00 | — | — | — | HostBusy |

Each completed trial joined 1,000 distinct messages on both clients to
painted rows and sampled screens. Each reported six denials and zero
unauthorized deliveries. Mira trial 5 was admitted. The clock burst then
failed with `instrumentation not ready, burst 75`. Its sanitized traces,
including the backend clock, are archived and digest-checked. Raw server
stderr and the PostgreSQL log were not copied. Theo trial 6 has only its
gate, Cargo manifest and failure records.

The top-level directories still hold the `5ebc6ec2` pair, now bound by
its tree record. Strict verification passes on this build without
`--require-retained` and fails with it.

These are local diagnostics. Checkpoint B requires reference hardware.

## Merge and backdating bypass

The council found a gap in the check above. It used `git log -1` on the
two directories, and default history simplification follows a merge to
the parent whose tree matches. A side branch that forked while the paired
build was current could edit `mira` or `theo`, update the record, and
merge after a later build. Its last change still descended from the
pair's start and not from the later build, so the check passed. The
same simplification applied to the `current.txt` walk.

Commit `f1fd2e61` walks `current.txt` and both directories with
`--full-history --topo-order`, so neither a merge nor commit dates can
hide or reorder a change:

- Every commit since the pair's build became current that changes
  `current.txt` or either directory must descend from that commit, and
  at least one directory change must exist.
- For every later build that became current, the directories must already
  hold the recorded trees in that commit, and
  `git rev-list --full-history HEAD ^<later> -- evidence/m0b/mira evidence/m0b/theo`
  must be empty.
- A commit without `current.txt` raises a clean `ValueError`.

New `RetainedPair` tests cover a merge from a side branch forked inside
the span, backdated commits on a side branch and on a later build, a pair
that changes inside its own span before a later build, and a missing
`current.txt`. The first two and the last fail against the previous
check. The existing tests are unchanged and pass. The `5ebc6ec2` pair
passed the new check: its last change, `e8180cf6`, lay inside its span,
and the `current.txt` history was linear. The
[reading-rule series](reading-rule.md) then retained a `9c594d1a` pair in
`06baed52`, which also passes, and archived the `5ebc6ec2` pair.
