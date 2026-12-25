# Slice 3b · handover, paused 24 December 2026

**Paused by the owner, and unfinished.** This branch, `chark1es/files-drive-captures`, starts from `a113a0c8` (`main` with #159). It has no pull request. The main code of slice 3b is written and compiles. Its own tests are mostly not written, some 3a tests fail, and neither simulation has run on it. Don't merge it as it is.

[The sync README](README.md), [the file log's README](../README.md), [the gate document](../../../docs/rust-redesign/drive-sync-gate.md) and [the backlog](../../BACKLOG.md) still describe 3a. None of them has been changed.

There is no Google adapter. Nothing here counts as an M0d pass, and Checkpoint B stays open.

## State

- `cargo check --locked -p aulora-sync --all-targets` passes with no warnings, and `cargo fmt --all --check` passes.
- The test run was stopped part way. Each case counts twice below, once for each drive type.

| Suite | Result on this code |
| --- | --- |
| `cases_commit` | 52 passed, 2 failed |
| `cases_head` | 26 passed, 10 failed |
| `cases_control` | 40 passed |
| `cases_evidence` | 40 passed |
| `cases_late` | Stopped: 18 passed, 6 failed, 8 with no result |

**Never run on this code:** `cases_workers`, `cases_changes`, `cases_aftermath`, `access`, `link`, `sync`, `crash`, `simulation`, `interleaved`, `ordinary`, the sync crate's unit and doc tests (the new rule tests and the `compile_fail` on `Drive` among them), every test of `aulora-files` (the new `tests/capture.rs` among them), clippy, `cargo deny`, the docs check.

### The failures

| Test | What happened | Reading |
| --- | --- | --- |
| `ex1_variant_…`, `i12_…`, `i14_…`, `i18_…` | `Active` where 3a expected `Blocked` | Intended (decision 3). Rewrite the expectation |
| `l_identical_content_…` | 3 gaps, not 1 | Probably open problem 1 |
| `k14_the_next_push_waits_…` | “suspected late completion” twice | Probably open problem 1 |
| `l1_a_late_2xx_…`, `ex8_step9_…`, `n_a_coalesced_…` | Not looked into | They assert what 3a left owed, so perhaps only the expectation |

`ex1_a_window_…` and `ex2_h_…` still pass while asserting `Blocked`, probably because of open problem 2. That is no evidence that they are right.

### Everyday use before this slice

The unmodified 3a code, 600 histories of `ordinary`: 532 without a race all ended active. Of 68 with a race, 22 ended blocked, 46 stopped as diverged and none active. 66 had an uninspected interval. The rates after this slice were never measured.

## Scope, from the brief

1. **Step 4 inspection** for every kind 3a owes: `interval`, `inspection` (L1, from the stored session boundary), `retired_inspection` (L4), `revision`, and what retirement finds. Placement by R14, order by R15, boundaries by R16, times by R17, known omissions by R19 across attempts and restarts.
2. **Capture** of an exact revision: pin if needed, `revisions.get?alt=media`, verify MD5 and size, stage and publish into the log. Never publish unverified bytes. A capture never moves the pair or the local head.
3. **Branches in the log**: one unresolved branch per push, keyed by operation, off that push's P. Chain only what E2 orders; the rest are siblings off P with G7 “order unproven”. Never extend an earlier push's branch. The smallest command in `aulora-files`, through its one guarded commit. A background `Holder` still can't save, create or resolve.
4. **Pins**: headroom counted from a bracketed snapshot, new pins only below 180, reuse at any count, `pin-headroom`, `pin-limit`, G3. Journal the intent (file, revision, operation, writer, prior flag) before the request. States `external`, `unattributed` with its reason, `owned`. Never unpin. Never promote.
5. **Gaps G1–G7** with the evidence the plan lists, once each, durable, after bounded retries.
6. **D17 cleanup** only for the synthetic adapter. “No delete on live grants” is structural: the `Drive` trait has no revision delete. RT1–RT7, RT5a–RT5e.
7. **Status** gains captures, gaps, pins held, headroom as a lower bound, the unpinned count and the 100-unpinned warning.
8. **Three leftovers in the backlog**: a window left open after a chunk that was recorded and never sent, or a session found inert; the pre-check's drain before the live grant check; the fake's download that is never stale.

Not in scope: notices, the conflicted copy, resolution, G8 review, disconnect (slice 4); routes, UI, a Google adapter; anything under `rust/server`, `rust/apps`, `rust/crates`, `rust/m0b`, or the root workspace's manifests and lockfile, which are inputs to a recorded benchmark. All work stays in `rust/files/`, the two docs and the backlog.

## Decisions the brief had made

1. R12 gains a fifth way to be accounted for: **captured**, meaning verified bytes in the log. A durable G2–G6 that names the revision also closes its item, except as in 2. Correct R12 in the gate document, dated.
2. A revision that may be newer than the pair (`doubtful`) blocks pushes. Verified bytes end that block, and so does proof that it is gone (`revisions.get` answers 404: a head can't be deleted). A failed pin or download (G3–G6) does not: the block stays, visibly. Read the head first: if it is the head, pull it and pin nothing. No head read clears a revision that was only listed.
3. After an inspection ends, with captures, gaps or both, G1–G7 don't stop the link: the `interval` block closes and pushes go on from U. G8 still stops it.
4. An inspection is a job of its own, with its own five retries and a deadline, resumable at every durable step. It doesn't hold the link's claim across a long download if a pull or push could go on safely; if that is unsafe, serialize it and say why.
5. Evidence is judged under the link's lock in the transaction that commits the result. `store::account` stays the one place that accounts for a revision.
6. Pins cost the user something permanent. Never pin the head, P's successor by pull, one of our own U, a revision already in the log, or one that a head read is about to import. Never pin twice for one capture. A crash between intent and answer reads the flag again before asking again.
7. The queued bytes and P stay held in the log as long as an open inspection or an unresolved branch needs them.

If one turns out wrong, take the option that can't lose a version, and say so.

## Lessons from earlier slices, from the brief

- **The fake was kinder than Drive.** Whatever a reply doesn't promise must vary: stale `revisions.get` metadata, a listing that shows a pin late or omits a pinned revision, a pin acknowledged and not yet visible, bytes served by an old copy, a purge at 100 unpinned revisions between listing and pin, an external pin between our read and our request. Don't invent guarantees; cite the gate document's facts.
- **“Seen earlier”, “higher version” and “absent” were taken as proof.** Say for each inference why it holds with one worker, two workers and stale answers. If you can't, refuse and record.
- **The judge accepted too much.** Every displaced revision Drive showed us ends in the log with the right bytes, or named by a gap whose reason the fake's history confirms. No gap says something false. No revision was pinned without need. No delete, no unpin. Captures hang off the right P, and no order is claimed that E2 doesn't give. An open block always has a way out or a visible reason.

## Written

| Where | What |
| --- | --- |
| `rust/files/src/{stage,apply,commit,payload,read}.rs`, its migration | `Command::Capture` and `Files::capture`. `conflicts.branch` names the push. `Conflict` shows it. `lock_file` is exported |
| `rust/files/tests/capture.rs` | Eight tests of that command, never run |
| `migrations/0001_sync.sql`, edited in place | `drive_pins`, `drive_pin_audit`, `drive_captures`; `held`, `lost`, `tries`, `look_at`, `seen_over` on revisions; permanent gaps G1–G8, unique but for G8; a trigger against promoting a pin |
| `src/rules/place.rs` | R14 and R15 as pure functions |
| `src/rules/capture.rs` | Counting pins, headroom, retries, attribution, D17's conditions |
| `src/rules/account.rs`, `src/store/account.rs` | What a gap leaves of a revision; when each inspection closes |
| `src/store/{captures,placement,pins}.rs` | What step 4 still wants, where a capture hangs, the pin journal |
| `src/engine/inspect.rs`, `pin.rs` | The `inspect` job: listing, omission, `revisions.get`, pin |
| `src/engine/capture.rs` | The `capture` job: download, verify, publish |
| `src/engine/cleanup.rs` | `audit_pins` for every adapter; deletion behind the `synthetic` feature |
| `src/engine/status.rs` | `captures`, `pins`, `GapNote`; `retry` also reopens failed captures |
| `push/send.rs`, `push/precheck.rs`, `watch.rs` | Scope 8: an unsent chunk is taken back, an inert session closes its window, the grant is checked before the drain |
| `tests/common/fake/` | Pins, media, purge at 100, refusal at 200, late pins, stale 404s, old copies, a stale head download |
| `tests/common/check/captures.rs` | The stricter judge, called from `check.rs` and at the end of both simulations |
| `src/engine/planted.rs` | Five new planted bugs: `UnverifiedCapture`, `ChainByTime`, `PinWithoutLooking`, `AskAgainUnread`, `GapEndsDoubt`. No test uses them and no seed is known |

## Not written

- A named test for each case and fixture: Ex1–Ex4, Ex7, Ex8, I2–I20, (a), (b), (d)–(f), (h), (i), (n), F1–F7, RT1–RT7, RT5a–RT5e, on both drive types, each seen to fail without its rule.
- Crashes at each step of an inspection and a capture; two workers on one inspection.
- Tests for the three leftovers and for the new status fields.
- Tests for the planted bugs. The older planted bugs' start seeds have moved too, because the histories draw more random numbers.
- New entries in both simulations' `REQUIRED` lists. `owed interval` and `owed revision` there may have become rare.
- Every document: R12's dated correction, the README, the backlog.

## Design choices, and why

- **Two jobs.** `inspect` runs under the link's claim, so that no pull imports a revision while a pin is spent on it. `capture` has a claim of its own on its job row and runs beside pulls and pushes. It reads immutable bytes, moves neither pair nor head, and is judged under the link's lock when it commits.
- **Siblings are separate `conflicts` rows with one `branch` name**, since a row has one tip. Each can be resolved with the existing command.
- **One revision for each run**, oldest first by E2, so that a chain grows in order. Three attempts, 1 and 10 minutes apart, each job with its own five retries. Then the gap.
- **A grace of 60 s** before a pin is spent on a revision that was only listed: Drive may only be slow to show it as head.
- **An observation now changes the link's row.** A commit of the log has a snapshot older than its lock, so without this a capture could be judged by less evidence than there is. It makes imports restart more often. The cost is unmeasured.
- **Pins belong to the Drive file, not the link**, so that unlinking and linking again keep them.
- **A retired session's match costs no pin.** Its item closes against the save that session had queued: the MD5 and size agree, which is all that a capture checks too.
- **An ID contradiction** opens an inspection. Its block closes once the file has been listed again. Under 3a it stayed for good.
- **A revision with no provable push** hangs off the open late completion's boundary, else off the base of the last push sent before it was first seen, else off the pair of that time. It always gets G7 “ambiguous placement”.

### Departures from the brief

- **One 404 is not taken as proof** (decision 2). A copy may not have heard of a new revision. G2 needs three such answers over at least eleven minutes, each with the file in reach. A later sighting makes the revision wanted again, and the gap stays.
- **G3 also covers “pin state unreadable”**: no stable listing to count pins from, or `revisions.get` kept failing.
- **G4 covers a file too large for the log**, which is not pinned, and **G6 content that the log refuses**. No listed reason fits either better.

## What is inferred about Drive, and why it holds

| Inference | Why |
| --- | --- |
| Head at a version between v_pc and v_c: after P and before U | Such a reply is true of its version, however stale it is or whoever records it first (fact K) |
| One before the other, if its highest version is below the other's lowest | The same. A head that came back after a deletion breaks the condition, and no order is claimed |
| Head above v_c: later than U | The same. It stops being a candidate |
| Before U, because the read that closed the bracket named U | **Not proof if that read was stale.** The gate accepts it. It decides only which G7 is written, never whether to capture |
| Omitted by a listing: G1 | Only for what was in the ledger before the listing was asked for, so it existed then |
| Not the head, so it may be pinned | Only as good as the newest head read. If every read is stale, the true head can be pinned needlessly. Nothing is lost |
| The flag is set after an intent | It says nothing of who set it: always `unattributed` |
| The pinned count | A lower bound: the listing and the pins Aulora has seen, together |
| An unsent chunk wrote nothing | Only the worker that recorded it could send it, and it knows that it did not |
| An inert session wrote nothing | Bytes were missing when nothing could be in flight. A stale send that lands later (L5) is matched by its digest, which opens the window again |

## Open problems

1. **A second G8 for one push.** Inspections run on stopped links and match digests there, so a push that already has a G8 seems to get “suspected late completion” as well. Planned: note the match and owe the inspection, but add no G8 if the operation is under review.
2. **Nothing wakes for `look_at`.** `next_due` knows only queued jobs, and `schedule` queues an inspection only once its time has come. A caller that sleeps until `next_due` misses the grace and the later attempts. The tests' `World::run` does exactly that, so it probably ends before most captures. Include the earliest `look_at` in `next_due`, or queue the job with `not_before`.
3. **Busy Drive files may use up the 180 pins.** After the first push, every pull lists the history, and each quick edit that a later one replaced is owed, then pinned. The gate's rules ask for this. Measure pins for each day in `ordinary` and take the number to the owner.
4. A capture of what turns out to be the head is imported again by the next pull, so its bytes are in the log twice and an unneeded branch stays open.
5. Two links to one Drive file can each count 179 and both pin.
6. `retry` and `approve_audience` now also reset `look_at`. Untested.

## Next steps, in order

1. Fix open problems 2 and 1, then run every suite listed above as never run.
2. Rewrite the 3a expectations that decision 3 changes, and look into the three `cases_late` failures.
3. Write the missing tests, one for each case and fixture.
4. Run both simulations, fix what they find, then find seeds for the planted bugs, three at least in this slice, and new ones for the old.
5. Measure everyday use again, and the pins it costs (open problem 3).
6. Write the documents.
7. For the final code, as the brief asks: 5,000 sequential and 2,000 interleaved clean histories; the CI `files` job at 20 minutes or less; fmt, clippy with `-D warnings`, `cargo deny check licenses`, the docs check and the whole `rust/files` workspace.
8. Open the pull request in the style of #159. The lead reviews, then a council once.

The brief's working rules still apply: synthetic fixtures only, small commits, files under about 500 lines (`tests/common/mod.rs` and `check.rs` are close), migrations edited in place while nothing is deployed, new dependencies only with a licence `cargo deny` accepts.
