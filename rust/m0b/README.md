# Local M0b diagnostics

Use the [runbook](../server/README.md#trial-registration-and-backend-traces)
for fresh databases and synthetic fixtures. Run commands from `rust/`.

## Recording when a group of milestones has settled

`benchmark` and `identity-archive` compare three recordings with the code: the M0b
series, the Identity-100 comparison and the licence record. Any change to an app,
crate, `server`, `m0b`, `licenses` or the lockfile outdates them, so they are made
once, after the last change of a group of milestones and the fixes from its reviews.

1. **Stop merging** into `main` until step 5. A merge that changes one of those paths
   in between makes the series stale, and it can't be repeated on the same commit.
2. Start **Rust recordings** by hand on `main`:
   `gh workflow run rust-recordings.yml --ref main`. It takes about an hour.
3. Branch from the recorded commit, download the three patches and apply them:

   ```sh
   git switch -c rust/recordings-<name> <recorded commit>
   gh run download <run> --pattern 'recording-*' --dir ~/.cache/aulora-scratch/recordings
   git apply --index --allow-empty ~/.cache/aulora-scratch/recordings/*/*.patch
   ```

4. Commit all three together in **one** commit. The ledger allows the archived pair and
   its successor only in the same one. Add the results from `series.md`, with a link to the
   run, to [the M0b evidence](../evidence/m0b/README.md), and the new commit and run to
   [the M0c evidence](../evidence/m0c/README.md).
5. Open a pull request. `benchmark` and `identity-archive` must pass on it. Merge it with a
   merge commit, then go on merging.

**Register the series whatever it shows.** A build without a clean trial in both
directions has no qualifying pair. The check passes and says so, and the earlier pair
stays as history. The workflow refuses a second series on a commit, so a disappointing
one can't be replaced. To try the workflow itself, use an earlier commit of `main`.

**What a GitHub runner can and can't show.** The runner is a virtual machine that nothing
else uses, but its physical host may be shared. The rules don't assume a quiet host. The
gate measures it before each trial, and the scheduler counters judge every half second
of it. All trials of a series run on one runner, so they share one build with one pair of
hashes. `benchmark` compares its executables with a capture of its own, because another
host can link other system libraries. On 28 December 2026 nine ordinary `benchmark` captures on
Ubuntu 24.04 joined all 1,000 messages to screen samples in both clients. None was clean:
three had warnings and six were contended. So a runner can record a series honestly, and may
well find no qualifying pair. It is never evidence for Checkpoint B.

[`archive.py`](archive.py) copies every attempt into the evidence and writes the ledger.
The workflow then verifies the result strictly on the same runner before it uploads it.

## Reproducing the executables

In a full clone on the same host, run
`python -B m0b/provenance.py --build --verify --strict`. Capture and
rebuild both disable incremental compilation and use Cargo's encoded
Rust flags to remap the absolute Rust workspace to `/aulora/rust`.
The Linux desktop also embeds 64 compile-time random bytes from
`zed-xim` via `ahash`. Only diagnostic builds set `CONST_RANDOM_SEED` to
`aulora-m0b-diagnostic-v1`. Runtime entropy and production builds are
unchanged. Strict verification compares both complete executable hashes.
Without `--build`, strict mode requires those executables to exist.
Use the same compiler, native libraries and build tools. A normal Cargo
build can replace these files with a different build profile.

## Quiet-host admission

With `--quiet-host`, after the locked build, sample busy tick fractions on
CPUs 0 and 1 over five seconds. Their sum must be at most 1.2 within
160 seconds. At the end of **each** sample check the whole host's one-minute
load average. Admit the first sample satisfying both the busy limit and
a load of at most 0.5 per available CPU. Use the smaller of process affinity
and the tightest cgroup v2 quota along the ancestor chain, including
fractional CPUs. A build spike can subside during the window. Keep sampling
after a busy reading and wait out the full deadline before rejecting.
Record both series and capacity in `gate.json`. Verification allows up
to one second of cumulative scheduling and recording overhead across
the five-second samples. A timeout must cover at least 155 seconds of
sampling and the full 160 seconds of elapsed time. At timeout report `HostBusy`
if the last load exceeded its limit, otherwise `TimeoutError`. Neither
rejection produces a latency observation.
Keep all attempts and the existing in-run scheduler and latency limits.

The historical whole-host tick estimator could finish a sample early.
Provenance pins its original trees, checks the recorded timeout window
and rejects unexpected traces. The subsequent pinned-only series uses
its original gate. Record the current build revision followed by the
output of `git ls-tree HEAD -- .cargo Cargo.toml Cargo.lock rust-toolchain.toml apps crates licenses m0b server`
in the evidence directory's `inputs.txt`. Strict verification requires full
history to check ancestry and byte identity with the capture commit.
A non-strict shallow check can only compare the record with HEAD. Changing
inputs and the record together can evade that limited check.

## Retained pair

The top-level `mira` and `theo` evidence directories hold the retained
pair. In `attempts.json`, the paired build's `mira` and `theo` entries
record each directory's Git tree under `tree`. No other build may record
one. Verification requires HEAD to hold exactly those trees, whether or
not the pair belongs to the current build. With full history the paired
build must have become current in `current.txt` exactly once. Every
commit since then that changes `current.txt` or either directory must
descend from that commit, and at least one directory change must exist.
Each later build ends the span: every parent of its commit must already
hold the recorded trees, and neither that commit nor any commit
reachable from HEAD but not from its parents may change either
directory. The walks use `--full-history` and `--topo-order`, so
a merge from a side branch or a backdated commit cannot hide an edit. A
commit without `current.txt` is reported as an error. A pair can
therefore enter or change only while its own series is current. A
later edit fails even when it also updates the record, including an
edit in the commit that names the later build. After staging a
new pair, read each tree with
`git rev-parse "$(git write-tree):rust/evidence/m0b/mira"`, and likewise
for `theo`. A non-strict shallow check compares only the record with HEAD.

## Superseded series

The same spans freeze every series whose build has been current. Once a
later build becomes current, its `supplemental/<build>` directory and
its ledger entry stay as every parent of that transition held them. No
commit from the transition on may change either one, so a superseded
trial cannot be rewritten together with its digest and summary. The
ledger entry is compared without its `tree` record. One commit may
archive the build's retained pair: its parent recorded the pair, which
passes the pair rule at that parent, and the commit drops the record and
adds each sender's retained trial. That trial holds the top-level files
by object ID and every CSV byte for byte in `traces.zip`. Stage the
archive, the next pair and its record in one commit. Series from before
`current.txt` named a build, and `supplemental/contended`, have no span,
so provenance pins their trees.

The builds to freeze come from the history of `current.txt`, not from the
ledger. Every superseded build must keep its ledger entry, so deleting an
entry together with its directory fails. Each build can become current
only once, including the current build, so naming an earlier build
current again cannot reopen its span. A ledger entry that never became
current must be the current build or a pinned series.

The pinned series that never became current, `10b4e6c8`, `92449f9e`,
`311bb211` and `3650b9c8`, have no span, so provenance pins them
directly. Each ledger entry must have its pinned SHA-256 over the
canonical JSON, and HEAD must hold no `xvfb/<build>` path for it. With
full history no commit may ever touch that setup path, and once a
commit first held the pinned entry or supplemental tree, no commit that
is not its ancestor may hold anything else. A setup record, ledger row
and operator log added to one of these series therefore fails, even
when the summary is recomputed and the supplemental tree is unchanged.

A merge that holds the evidence directory exactly as one parent did,
while every other parent holds it as its merge base with that parent did,
changes no evidence. The walks skip it, so a `--no-ff` merge onto a base
without `current.txt` is not a second transition. Every commit on either
side is still walked, and a merge that drops or combines evidence changes
is checked like any other commit.

## Setup failures

An attempt can fail before the gate takes its first sample, for example
when Xvfb exits at startup. Register it in the series with every other
attempt, in its original number. Keep its directory unchanged under
`evidence/m0b/xvfb/<build>/<sender>/<attempt>`, next to the operator's
log as `operator.log`, and leave the gated trials in `supplemental`.
The ledger row adds `"setup": true` and the SHA-256 of its `cargo.json`.

Provenance checks each record rather than its label. The directory must
hold exactly `cargo.json` and `failure.txt`. The failure must be a single
exception name, and the Cargo manifest must match the series build and
the gated trials' binaries. The gate writes `gate.json` after every
sample, and only an admitting sample starts the clients, so an attempt
without a gate record cannot have been admitted. Once the build is
superseded, these records are frozen with the rest of its series.
`xvfb/0a6990d2` and `xvfb/1c8459db` predate the rule and stay pinned,
unregistered.

## Operator log

Run a registered series with [`series.sh`](series.sh). Before each phase
starts, `run.py` prints `M0B phase setup`, `M0B phase gate` (with
`--quiet-host`) and `M0B phase capture`, and on failure
`M0B failure <exception>`. The operator writes one line per event to
`target/m0b/<build>/operator.log`: the plan with the build, each start,
each end with its exit status, last phase, failure and capture digest,
and finally `series finished: mira <n>, theo <n>`. The capture digest is
`python -B m0b/attempts.py <attempt>`, computed as the attempt ends: the
SHA-256 of the canonical JSON map from each CSV trace and `report.json`
to its SHA-256, or `none` when the attempt has neither. Archiving keeps
the map, so put every CSV of an archived attempt in its `traces.zip`. Commit that log unchanged as
`evidence/m0b/xvfb/<build>/operator.log` with the series, whether or not
any launch failed before the gate.

Provenance matches the log and the registered attempts both ways. The log
starts with its plan, every plan line names the build, and attempts run
one at a time, numbered from 1 per direction, each start followed by its
end. Nothing follows the final count, which must match the attempts
logged. Each logged attempt must be exactly one registered attempt with
the same sender, number and outcome, and each registered attempt must be
logged. Exit 0 is a complete capture logged in the capture phase. A setup
failure is logged in the setup phase with the failure its record names.
For a gated failure, the gate record, bound to the row by its digest and
validated, decides admission. A rejection is logged in the gate phase,
and any failure after admission, such as a `TimeoutError` while waiting
for deliveries or screens, in the capture phase, each with the failure
its record names. Every logged capture digest must match the archived
attempt, and no two attempts in a direction may log the same capture.
Independently, no two complete trials in a direction may hold the same
traces and report. The `a24b916e` and `84b9e276` logs predate digests.
Provenance accepts them without digests only by blob ID, and both
series are frozen by their spans. Every other whole log must record a
digest for each attempt. Every series registered
after `1dc6de78` must keep its whole log. Earlier series did not commit
one. `xvfb/9968cb8c/operator.log` is the first launch's log of that
series and records only its setup failures, by exit status, so it
accounts for those alone.

The repository ignores `*.log` except these operator logs. The rule came
late for `xvfb/9968cb8c/operator.log`, which joined its series after
`9968cb8c` was superseded. Provenance pins that one file by blob ID, and
the freeze allows only its addition, unchanged.

## Append-only series

With full history, a series is append-only while its build is current:
for the current build from the commit that made it current through HEAD,
and for each superseded build up to the commit that superseded it. No
commit in that span may remove, renumber, reclassify or edit a committed
trial or setup directory, change or drop a committed ledger row or a
recorded retained-pair tree, or rewrite the operator log, which may only
grow. The freeze covers each series after its span. Across all of
history, a setup path may never hold anything but a setup record's
`cargo.json` and `failure.txt` and the operator log, so a gated or
measured trial cannot pass through it even briefly. Commit `af47d8c4`
registered the 9968cb8c setup failures by renumbering that series'
gated trials 3–8 before this rule. Provenance exempts exactly that commit.

## Xvfb completion

Each Xvfb screen and desktop is 1440 × 1800, allowing more rows per paint.
The report records both clients’ shared logical viewport. An inserted ID
with no visible paint invalidates the environment as `ViewportOverflow`.
Exclude the attempt from latency and selection. Keep its sanitized traces.

Delivery and Ack run independently of GPUI painting and the four-millisecond
Xvfb sampler. After all deliveries and acknowledgements, allow up to eight
seconds for both windows to join every fixture ID to a sampled screen
through its visible row callback. Keep sampling clocks afterward so the
last frame has an upper bracket. On timeout the log identifies the client,
missing IDs and last painted frame, or indicates missing insertion or paint.
A permanently missed frame still fails the run. The reducer independently
checks both complete joins, uniqueness, delivery order and clock bounds.
