# Drive sync engine · M0d slice 3a

The server side of two-way Google Drive sync for linked Office files and PDFs:
links, the observation ledger, discovery through Changes, pull, classification,
in-place push with proven commit, session states, late completion and the later
head. The rules are [the gate document][gate] and
[Two-way Drive sync][plan]; names such as R6 or K13 in the code are theirs.

**This is not an M0d pass, and nothing here has run against Google.** The only
implementation of the `Drive` trait is the [deterministic fake](tests/common/fake/mod.rs)
in the tests, built from the behaviour the gate document records and leaves open.
There is no HTTP adapter, no OAuth and no UI. Interval inspection, captures and
pins (3b), and the conflicted copy, resolution delivery, notices and access (4)
are not built: where the engine reaches them it records what is owed and stops.

[gate]: ../../../docs/rust-redesign/drive-sync-gate.md
[plan]: ../../../docs/rust-redesign/architecture.md#two-way-drive-sync

## Design

| Part | Holds |
| --- | --- |
| [`rules`](src/rules/mod.rs) | Every decision as a pure function: session states and the fence (R0), completion and identity (R1–R3), what accounts for a revision (R12), classification and head order (R21, R23), digest matching and retirement (R7), budgets |
| [`store`](src/store/mod.rs) | The rows next to the log |
| [`engine`](src/engine/mod.rs) | The I/O: jobs, claims, provider calls, budgets |
| [`drive`](src/drive.rs) | The calls the plan allows. No `drives.list`, pin, delete, permission or create call exists. Revision calls have no `supportsAllDrives` parameter to send |

Time comes from an injected `Time`, IDs and jitter from an injected `Ids`. No
database lock is held across a provider call
(`workers::no_lock_is_held_across_a_provider_call`). A worker claims a link with
a generation and a lease. Every change of the pair or a push, every session
transition, every request on a session, and every retry or attempt a job spends
checks the generation. Observations, traversals and halts do not: a stale worker
can only add evidence.

Imports go through the log's one guarded commit
([`Files::import`](../src/commit.rs)), with a hook that writes the sync rows in
the same transaction. The log gained that command, the hook, and `Holder`: what a
background job reads and imports as, a type that no save, create or resolve
takes.

The lock order is the [log's](../README.md#lock-order): gate, file head (and
holds under it), link rows by ID, then that link's jobs, then a Changes cursor,
then objects and streams. A link row is always locked `FOR NO KEY UPDATE`.
`FOR UPDATE` would also stop the foreign-key check of whoever inserts a job for
the link, while the holder may be about to queue that same job: a deadlock.

## What accounts for a revision

Record order says nothing about which of two revisions is older: a listing
carries no version, and Drive may answer several head reads in a row from a stale
copy. So R12 has one invariant instead of a cutoff. At every commit, each
revision a link has ever seen is imported, one of our pushes', the original,
history at linking, older by E2, a candidate of a push interval, or **owed by
name** as a `revision` item.

[`store::account`](src/store/account.rs) is the one place that keeps it, over the
pure rules in [`rules::account`](src/rules/account.rs). It runs in every
transaction that adds an observation, moves the pair or matches a digest, so no
crash falls between seeing a revision and owing it.

```text
 first sighting ─▶ accounted for? ── yes ─▶ nothing owed
                        │ no
                        ▼
              owed, unsettled ─▶ no push sends; a pull is queued
                        │ a pull ran and did not import it
                        ▼
               owed, settled ─▶ blocks pushes only while it may be newer than
                        │       the pair: its time is not known to be before the
                        │       pair's, and it was not head below a later head
                        ▼
            closed once imported, a candidate, or older by E2
```

*Older by E2* means seen as head only below the version that confirmed the pair,
and never between the base of one of our own pushes and that push's completion.
What was head in there, our write may have displaced.

A push that a pull follows is stopped again only by a revision nobody had seen,
or by a block, and a blocked link sends nothing. The push job's ten minutes bound
the rest. A head read never clears a revision that was only listed: a listing has
no version to compare with, and the read may be stale whatever its version.

## Two workers and the ledger

A link's claim serialises its jobs. A drain takes no claim, and a stale worker
may still be writing, so observations arrive in the middle of another worker's
push. Two things keep that safe:

- **(a) One lock.** The one function that inserts an observation first locks the
  link's row; a Changes page locks every link it touches, by ID, before its first
  row. So within a link `seq` order is commit order, and whoever holds the lock
  sees every row there is.
- **(b) A last look before every payload send.** In the transaction that records
  the send, under that lock: the grant, the holder's access, the audience, the
  halts, the push deadline, every revision settled, and for the final chunk no
  other head at the pre-check's version or later (R23).

What moves the pair reads everything it rests on in that same transaction: the
reply, the ledger (R1–R3, R20), the complete traversals and whether one was
stable (R2, R11), access and halts. `lock_link` reads the link in a second
statement, because one that waited for a lock still sees other tables as they
were before.

`seq` is used only for what it does prove, that a row was there before something
else happened:

| Where | Why it holds |
| --- | --- |
| The completion body's head (R1) and other copies of the bytes (R2) | The newest row is taken under the lock when a final chunk is recorded. A revision seen by then existed before the chunk left, so it is not U |
| A session's floor (R7) | The same row, of the first final send |
| `first_seq` | Under the lock, the first insert has the lowest `seq` |
| Head order (R23, C2, C5) | Compares with rows below its own, all committed. A newer view that committed first makes a read look stale, which costs a reread |

An import runs in the log's serializable transaction, whose snapshot is older
than its lock. Opening a halt changes the link's row, so such an import starts
again; an observation it cannot see has opened its own item; and a grant or
reader that changes meanwhile counts as changed after the import.

Jobs have the same problem without a `seq`. A pull or drain asked for while one
runs is queued anew when it ends, finished or paused, with a budget and deadline
of its own; and a claim acts on the job as it is when claimed.

## A push

```text
 scheduled ─▶ R7: settle outstanding sessions ─ wait / G8
                  │
                  ▼
 drain, head is P, all accounted for? ── no ─▶ queue a pull, try again
                  ▼
 journal intent ─▶ open session ─▶ all but the last chunk ─▶ S_b stable? ── no ─▶ paused (I13)
                  │                                          and nothing new in it? ─ no ─▶ abandon
                  ▼
 pre-check (drain, authority, queued head, P and m_P at a fresh version) ─ no ─▶ abandon
                  ▼   ≤ 2 s (R24), and a last look under the lock ─ not as it was ─▶ abandon
 final chunk, head read each second (R13)
      │ 2xx                 │ error                  │ 308 lacking      │ 308 full
      ▼                     ▼                        ▼                  ▼
 judge body (R1, R3)   status query (R4, R6)    fresh pre-check,     15 min job (K14),
      │                  404: K7, else G8       resume, ≤ 2 (R5)     then G8
      ▼
 S_a traversals; under the lock, R1–R3 again ── ambiguous ─▶ G8: stop, keep the pair
      ▼
 receipt and pair at U; candidates, unstable S_a or missing P ─▶ owed "interval", pushes blocked
      ▼
 separate head read: not U ─▶ ordinary pull against U
```

A restart continues from the journal. Before the final chunk was recorded the
push begins again at step 1; after it, the same operation asks its own session.

## A session (R0)

```text
            R1–R2 from the final reply                status reply, qualifying 404
   active ───────────────────────────▶ reconciled ◀────────────────────── outstanding
     │  ▲ R5 resume                                                          ▲  │
     └──┼──── lost reply, failed check, full bytes, takeover, abandoned ─────┘  │ 308 lacking,
        └───────────────────────────────────────────────────────────────────────┤ nothing in flight
                                                                                ▼
                                                                              inert
```

Payload goes only to `active`. `outstanding` gets fenced status queries until
completion is known. `inert` and `reconciled` get none and are watched: every new
revision is matched against every digest until seven days after the last
request, and digests are kept for ever.

The queued bytes are held (`pending_delivery`) for the operation until its U is
proven or its watch ends, since until then it may complete late, and beyond that
while a G8 on it waits for review.

## A link that stopped

`status` gives a state, every open reason, notices, the pair, gaps and what is
owed. Each reason is a row of `drive_halts` that opens and closes by itself; the
state is the worst of the open ones.

| State | Meaning | What closes it in 3a |
| --- | --- | --- |
| `active` | Pushes and pulls go on | |
| `blocked` | No pushes; pulls go on. A revision that may be newer than the pair, an uninspected interval, or an ID contradiction | The first closes when that revision or a later one is imported, or, if it was once head, when a later head is another. An interval closes once every candidate has been imported and it has no gap. The rest needs step 4 (3b) |
| `stopped` | Nothing moves: G8, divergence, lost access, the file gone or moved, content the log refuses, a changed audience | Only the audience: `approve_audience` with the audience `status` showed an editor, refused if it has changed since. It closes that reason and no other. G8 review and delivery are later slices |

A notice is the reason of a paused job. It stays until a later job of the same
kind has ended or an editor asks for a `retry`, so a pull never silences a push.
A paused push says nothing more once the pair has reached the file's head
another way. A save that will not reach Drive by itself is therefore always in
the reasons or the notices.

Owed kinds: `revision`, `interval`, `inspection` (after a suspected late
completion), `retired_inspection`, `delivery` (the conflicted copy).

## Schema

[The migration](migrations/0001_sync.sql) applies on top of the log's.

| Table | Holds |
| --- | --- |
| `drive_grants` | Holder and an opaque reference to the credential |
| `drive_links`, `drive_link_grants` | One authority per workspace, Aulora file and Drive file; the common pair, with the version that confirmed it; claim |
| `drive_halts` | Why a link does not go on, one row for each reason |
| `drive_observations` | The ledger. Only added to |
| `drive_revisions` | One row per revision ever seen: first sighting, attribution, import, the interval it is a candidate of, annotation |
| `drive_imports` | `(link, drive file, remote revision)`, once |
| `drive_cursors`, `drive_jobs` | Changes tokens; queued work with deadlines and retry counters |
| `drive_pushes`, `drive_windows`, `drive_traversals` | The journal of a push, its pre-checks and timings, its complete listings |
| `drive_sessions` | R0 and R7 facts. Never deleted; the URI is encrypted |
| `drive_gaps`, `drive_owed` | G7 and G8 with evidence; what later slices must do, and each revision nothing accounts for |

## Cases

Each test below runs as `<name>::my_drive` and `<name>::shared_drive`.
`commit`, `late`, `head`, `changes` and `link` are the files
`tests/cases_*.rs` and `tests/link.rs`; access and budgets are in
`tests/access.rs`.

`workers` is `tests/cases_workers.rs`, the two-worker cases. `evidence` and
`control`, also `tests/cases_*.rs`, have a test for each finding of the review of
#159: what a link has seen and says about it, and what it lets go on.
`aftermath` is what is left once a push has ended.

| Case | Test |
| --- | --- |
| K0 | `commit::k0_a_rate_limited_final_chunk_goes_to_a_status_query` |
| K1 | `commit::k1_a_completion_body_and_its_listing_prove_u` |
| K2 | `commit::k2_a_2xx_without_a_body_is_g8`, `k2_a_body_naming_another_file_is_g8`, `k2_a_head_known_at_the_pre_check_is_g8`, `k2_a_body_with_other_bytes_is_g8` |
| K3 | `commit::k3_a_status_reply_proves_u_after_a_lost_one` |
| K4 | `commit::k4_a_status_reply_without_a_body_is_g8` |
| K5 | `commit::k5_a_308_resumes_after_a_fresh_check_of_the_same_base`, `k5_a_partial_308_resumes_from_the_stated_offset`, `k5_a_session_is_resumed_twice_and_no_more` |
| K6 | `commit::k6_a_308_over_a_new_head_abandons_and_pulls` |
| K7 | `commit::k7_a_404_after_a_qualifying_308_reconciles_with_no_gap`, `k7_a_404_after_a_lost_reply_is_g8`, `k7_a_404_after_a_308_in_flight_is_g8`, `k7_no_recorded_range_is_no_proof` |
| K8 | `commit::k8_a_refused_status_query_is_g8`, `k8_status_queries_that_keep_failing_end_in_g8` |
| K9 | `commit::k9_a_named_head_in_no_traversal_is_g8` |
| K10 | `commit::k10_two_unseen_revisions_with_the_bytes_are_g8` |
| K11 | `commit::k11_a_status_reply_naming_a_later_copy_is_g8` |
| K12 | `commit::k12_a_head_missing_from_one_complete_traversal_is_g8`, `k12_no_complete_traversal_is_g8_not_g7` |
| K13 | `commit::k13_an_in_window_sighting_of_u_is_not_a_late_completion` |
| K14 | `commit::k14_a_full_range_is_never_resumed_and_ends_in_g8`, `k14_the_next_push_waits_and_a_late_2xx_is_g8` |
| L1 | `late::l1_a_late_2xx_before_another_push_is_g8`, `l1_a_late_completion_seen_through_changes_is_g8` |
| L2 | `late::l2_the_push_waits_only_while_a_request_could_be_in_flight`, `l2_a_dead_workers_lease_holds_the_next_push` |
| L3 | `late::l3_a_late_u_behind_c_is_found_after_a_restart` |
| L4 | `late::l4_a_stale_send_to_an_inert_session_is_g8_during_the_watch`, `ex8_step9_a_retired_digest_is_a_record_and_blocks_nothing` |
| L5 | `late::l5_a_worker_that_wakes_late_is_refused_by_the_fence`; the residual send is L4 |
| C1 | `changes::c1_a_coalesced_entry_hides_nothing_that_matters` |
| C2, C4 | `changes::c2_c4_a_lower_version_is_recorded_without_moving_back`, rule test `heads_are_ordered_by_version` |
| C3 | `changes::c3_one_version_with_two_heads_pauses_the_pull`, `c3_inside_an_open_push_is_g7` |
| C5 | `changes::c5_a_lagging_pre_check_is_read_again`, `c5_a_pre_check_that_never_catches_up_pauses` |
| Ex1 (steps 1–3, 5 without the capture) | `head::ex1_a_window_revision_is_owed_and_u_is_paired`, `ex1_variant_an_in_window_read_sees_b_before_u` |
| Ex2 | `head::ex2_h_a_later_client_time_does_not_exclude_a_candidate` |
| Ex3, fixture (d) | `head::ex3_d_a_later_head_is_imported_off_u`, `ex3_i8_a_member_later_by_time_is_still_owed` |
| Ex4 a–e (I9–I15) | `head::i9_…`, `i10_…`, `i12_…`, `i13_…`, `i14_…`, `i15_…` |
| Ex5 a–m | the K tests above; `commit::ex5k_…`, `ex5m_…` |
| Ex6 | the C tests and `changes::k_*` |
| Ex8 1–4 | `late::l3_…`, `l1_…`; 5–6 `l2_…`; 6′ K14; 6″ K7; 7, 7′ L5, L4; 8 `n_opus_stale_u1_displaces_b_which_stays_owed_past_the_watch`; 9 `ex8_step9_…` |
| Ex9, I21, I22, fixture (o) | `evidence::a1_…`, `a2_…`, `r12_…`, and both simulations |
| Fixture Sync 1 | `sync::ordinary_sync_*`, `link::*` |
| Fixtures (h), (j), (k), (l), (n) | `head::ex2_…`; the commit cases; `changes::*`; `head::l_identical_content_…`; `late::*` |

**Left to 3b:** the placement and capture halves of I2–I8 and I16–I20 (E2
membership, G1–G7 from capture, order and siblings), every pin and D17 (Ex7,
fixtures (b), (e), (f)), and the step 4 inspections that `revision`,
`inspection`, `retired_inspection` and `interval` record.
**Left to 4:** the copy and resolution (fixture 3), notices (g), access (4),
disconnect and reconnect, and review of a G8.

## Invariants

[`tests/common/check.rs`](tests/common/check.rs) judges them after the tests,
from the fake's true history, which the engine cannot read.

| Invariant | Checked by | Also |
| --- | --- | --- |
| No acknowledged revision is lost or changed; no Drive edit goes under an Aulora write without a record that names it | `nothing_lost` | `head::ex1_…`, `late::*`, `evidence::*` |
| Whatever a living worker was told is in the ledger | `told_is_written` | |
| The pair names only bytes that were head on Drive and a revision with the same digest | `pair_and_imports` | `link::a_torn_download_…` |
| U is accepted only with proof | `proofs_and_echoes` | the G8 cases, planted bug |
| An import happens once, is never pushed back | `pair_and_imports`, `proofs_and_echoes` | `link::an_import_never_goes_back_to_drive` |
| Sync goes on or stops visibly | `went_on_or_said_why`; `history::settled` | the deadline and budget tests |
| No call outside the plan; budgets hold across restarts | the fake's violations, `went_on_or_said_why` | the crash tests |

## Proof

- **Crashes** ([`tests/crash.rs`](tests/crash.rs)): a push, a lost reply, a
  resume, a pull, a raced push, a divergence and a retirement each die at every
  probe point in turn, then must reach the same result. Real processes are
  killed at each named point of two of them.
- **What Drive does not promise.** In both simulations, by seed: the Changes log
  lags by up to 20 minutes, up to nine head reads in a row miss a write, listings
  run ahead of the head, and one write in three is missing from listings for a
  minute or for nine days, past the watch. After the watches retire, everything
  is listed and the last reread is judged too.
- **Interleaved** ([`tests/interleaved.rs`](tests/interleaved.rs)): two or three
  engines, each with its own connections, on one database and two links that
  share a log. They stop before and after every provider call and commit, so
  also between an insert and its commit, and a seeded choice says who goes on,
  while others write, workers die and time passes. Each history has a database
  of its own, a standing worker does nothing at all, and one counts as waiting
  only when Postgres says it waits on the lock of one that stands: so a seed
  replays step for step, which a test checks. A run must also have reached
  everything in `REQUIRED`. 100 histories by default; `SIM_INTERLEAVED` sets how
  many, `SIM_FIRST` from where, `SIM_SEED=n` replays one. Each test runs three at
  a time; a long run of one test alone may set `SIM_THREADS=10`.
- **Simulation** ([`tests/simulation.rs`](tests/simulation.rs)): 1,000 seeded
  histories by default. `SIM_HISTORIES=10000` runs more, `SIM_FIRST` says from where, `SIM_SEED=n` replays one
  and prints its evidence. A full run must also have reached each outcome in
  `REQUIRED`.
- **Planted bugs** (`planted` feature, test builds only): the simulation fails
  for each of accepting U by content, resending after a lost reply, saving the
  cursor before its jobs, and trusting a pull's first head read. Both fail for
  R12's first rule, which took whatever was recorded before the send for older:
  once with an edit seen before the send, once with one first seen after the
  watch. The interleaved one also finds the edit lost without (a) and (b).
- **Everyday use** ([`tests/ordinary.rs`](tests/ordinary.rs)): a day of saves on
  both sides, then the end of the watches. It counts how often links end blocked
  or stopped, and fails if more than one in twenty do with no race.

Run them with the [log's services](../README.md#run):
`cargo test --locked -p aulora-sync`.

## Choices where the documents were silent or in tension

Each takes the side that cannot lose a version or write to Drive on a guess.

- **Retry split.** “2 are reserved” is read strictly: at most 3 before the final
  chunk and 2 after it.
- **Deadlines before the pre-check.** A push job has 10 minutes from creation,
  checked before every payload send; the push deadline starts at the final
  pre-check. The largest file the log takes, 100 MiB, needs under three minutes
  of payload at the gate's 1 MiB/s.
- **A failed non-final chunk** ends that session and pauses. Only R5 resumes.
- **Interval not inspected** blocks pushes but not pulls, so that fixture (d)'s
  import of C off U still happens.
- **A push that may have written** has a window with no upper end until a reply
  proves the version. A head seen in it is owed, however old it is by now.
- **A push that commits while access is gone** is recorded: Drive already did it.
  The link stops in the same transaction.
- **A disconnected grant's** credential is not used again, not even for a status
  query. A push still waiting for its answer ends in G8.
- **“Any previous worker's lease”** is recorded on the sessions at takeover.
- **A push deadline that has passed** after the final chunk, with no proof, is
  G8 without another query.
- **K14** ends the push job; the session's own job decides.
- **A paused push** is not retried by itself.
- **A head that returns to an older revision** stops the link: the import for it
  has already happened.
- **A changed audience** stops the link until an editor approves it.
- **A chunk size** that is no multiple of what the adapter states, or over 64 MiB,
  is refused when the engine is made. Rounding would run with a size nobody set,
  and hide a wrong configuration until someone measured it.

## Not covered

- No real adapter: how `supportsAllDrives`, `Range`, errors, deadlines and the
  256 KiB chunk multiple appear on the wire is untested, as are assumptions
  A1–A15.
- The interleaving switches only at probe points: statements of one transaction
  between two of them run together, and in-window head reads are not a place to
  switch. At most one worker waits for a lock at a time, because Postgres does
  not say which of two is next. All workers share a process.
- A worker paused between recording a send and making it, for longer than the
  request's deadline and margin, can still commit after a takeover (I19). The
  fake counts it as a stale write that the engine has to notice.
- Linking only imports a picked file as a new Aulora file. Files the app creates,
  and linking an existing Aulora file, need `files.create` or a later decision.
- Private and workspace links, manager approval and disconnect are not modelled.
- Whole files are held in memory, several copies at a time.
- Many links, many workers and Drive quotas per project are not load-tested.
  One worker takes one job at a time.
- The ledger is read whole for each proof, and grows without bound.
- A displaced revision that no reply ever names cannot be recorded (I19). Nor can
  one that only a process which then died was told of, until Drive shows it again.
- An edit made while the file is being linked is taken for history if the listing
  shows it, its client gave it a time no later than the original's, and every head
  read up to the first push is stale (R12, rule 3). It then goes unrecorded.
