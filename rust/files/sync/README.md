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
| [`rules`](src/rules/mod.rs) | Every decision as a pure function: session states and the fence (R0), completion and identity (R1–R3, R12), classification and head order (R21, R23), digest matching and retirement (R7), budgets |
| [`store`](src/store/mod.rs) | The rows next to the log |
| [`engine`](src/engine/mod.rs) | The I/O: jobs, claims, provider calls, budgets |
| [`drive`](src/drive.rs) | The calls the plan allows. No `drives.list`, pin, delete, permission or create call exists. Revision calls have no `supportsAllDrives` parameter to send |

Time comes from an injected `Time`, IDs and jitter from an injected `Ids`. No
database lock is held across a provider call
(`workers::no_lock_is_held_across_a_provider_call`). A worker claims a link with
a generation and a lease. Every change of the pair or a push, every session
transition and every request on a session checks the generation. Observations,
traversals, retry counts and halts do not: a stale worker can only add to them.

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

## Two workers and the ledger

A link's claim serialises its jobs. A drain takes no claim, and a stale worker
may still be writing, so observations arrive in the middle of another worker's
push. Three things keep a Drive edit from being lost then:

- **(a) `seq` order is commit order within a link.** The one function that
  inserts an observation first locks the link's row; a Changes page locks every
  link it touches, by ID, before its first row. A row that cannot yet be seen
  therefore has a higher `seq` than every row that can.
- **(b) A last look before the final send.** In the transaction that records the
  send, under that lock, the push is refused if the link was halted or if any
  observation at the pre-check's version or later names another head. It then
  runs the pre-check again (R23, R24). This needs (a): alone, it cannot see a
  sighting that is written and not committed.
- **(c) E2 outranks the row.** A revision seen as head at a version above the
  confirming read's is newer, whatever its `seq` (R14).

Also, “older” ends at the newest row committed *before* the confirming read was
asked for, not at the row that records its answer.

Everything that reasons from `seq`, or from “already seen”:

| Where | Verdict with concurrent writers |
| --- | --- |
| Candidates (R12) and U's identity (R2) | Safe. Bounded as above, and judged under the link's lock in the transaction that moves the pair, so nothing can commit in between |
| The completion body's head (R1) | Safe. Uses the row of the *final* pre-check, resumes included. A head recorded by then is refused as U, which errs towards G8 |
| A session's floor (R7) | Safe. The newest committed row when the session is made, under the lock, raised to the first final send's cutoff and never by a resume. Bytes seen by then were not that session's |
| The pair's boundary and retirement (R7) | Safe. The cutoff and version of the read that confirmed the pair; a later head by E2 is captured whatever its row |
| Digest matching and the unchecked rows (R7) | Safe since they are read, matched and ticked off in one transaction, under the lock and a current claim. Retirement matches in the transaction that closes the watch |
| `first_seq` | Safe. Under the lock, the first insert has the lowest `seq` |
| A head that went back to an older revision | Safe. Reads imports and attribution, not `seq`; only the claim holder writes them |
| Head order (R23, C2, C5) | Safe. Compares with rows below its own, all committed. A newer view that committed first makes a read look stale, which costs a reread |
| One version, two heads (C3) | Safe. Decided under the lock, which a push also takes to open and to end |
| The import that moves the pair | Safe. A sighting that commits after the second head read is above the cutoff, so it is never “older” |
| A Changes page whose cursor another drain moved | Safe. What it saw is recorded all the same: a later pre-check has to hold against it |
| Gap evidence, the previous observed head, `sent_at` rows | Records only; nothing is decided from them |

Jobs have the same problem without a `seq`. A pull or drain asked for while one
runs is queued anew when it ends, finished or paused, with a budget and deadline
of its own; and a claim acts on the job as it is when claimed.

## A push

```text
 scheduled ─▶ R7: settle outstanding sessions ─ wait / G8
                  │
                  ▼
 drain, head is P? ── no ─▶ queue a pull, try again
                  ▼
 journal intent ─▶ open session ─▶ all but the last chunk ─▶ S_b stable? ── no ─▶ paused (I13)
                  ▼
 pre-check (drain, authority, queued head, P and m_P at a fresh version) ─ no ─▶ abandon
                  ▼   ≤ 2 s (R24), and a last look at the ledger ─ another head ─▶ pre-check again
 final chunk, head read each second (R13)
      │ 2xx                 │ error                  │ 308 lacking      │ 308 full
      ▼                     ▼                        ▼                  ▼
 judge body (R1, R3)   status query (R4, R6)    fresh pre-check,     15 min job (K14),
      │                  404: K7, else G8       resume, ≤ 2 (R5)     then G8
      ▼
 S_a traversals; under the lock, U identity (R2) ── ambiguous ─▶ G8: stop, keep the pair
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

## A link that stopped

`status` gives a state, a reason, a notice, the pair, gaps and what is owed.

| State | Meaning | How it ends in 3a |
| --- | --- | --- |
| `active`, with a notice | The last job paused: a deadline, a spent budget, a file that would not settle | A new save, a new change in Drive, or `retry` |
| `blocked` | No pushes; pulls go on. Owed `interval` or `retirement`, or an ID contradiction | Needs step 4 (3b) |
| `stopped` | Nothing moves: G8, divergence, lost access, the file gone or moved, content the log refuses, a changed audience | Only the audience case: `approve_audience` with the audience `status` showed an editor, refused if it has changed since. A block from before comes back. G8 review and delivery are later slices |

Owed kinds: `interval`, `inspection` (after a suspected late completion),
`retired_inspection`, `retirement`, `delivery` (the conflicted copy).

## Schema

[The migration](migrations/0001_sync.sql) applies on top of the log's.

| Table | Holds |
| --- | --- |
| `drive_grants` | Holder and an opaque reference to the credential |
| `drive_links`, `drive_link_grants` | One authority per workspace, Aulora file and Drive file; the common pair, with the ledger row and version that bound it; claim; state, and a block kept while something else stops the link |
| `drive_observations` | The ledger. Only added to |
| `drive_revisions` | One row per revision ever seen: first sighting, attribution, import, annotation |
| `drive_imports` | `(link, drive file, remote revision)`, once |
| `drive_cursors`, `drive_jobs` | Changes tokens; queued work with deadlines and retry counters |
| `drive_pushes`, `drive_windows`, `drive_traversals` | The journal of a push, its pre-checks and timings, its complete listings |
| `drive_sessions` | R0 and R7 facts. Never deleted; the URI is encrypted |
| `drive_gaps`, `drive_owed` | G7 and G8 with evidence; what later slices must do |

## Cases

Each test below runs as `<name>::my_drive` and `<name>::shared_drive`.
`commit`, `late`, `head`, `changes` and `link` are the files
`tests/cases_*.rs` and `tests/link.rs`; access and budgets are in
`tests/access.rs`.

`workers` is `tests/cases_workers.rs`, the two-worker cases.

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
| Ex8 1–4 | `late::l3_…`, `l1_…`; 5–6 `l2_…`; 6′ K14; 6″ K7; 7, 7′ L5, L4; 8 `n_opus_stale_u1_displaces_b_then_retirement_captures_it`; 9 `ex8_step9_…` |
| Fixture Sync 1 | `sync::ordinary_sync_*`, `link::*` |
| Fixtures (h), (j), (k), (l), (n) | `head::ex2_…`; the commit cases; `changes::*`; `head::l_identical_content_…`; `late::*` |

**Left to 3b:** the placement and capture halves of I2–I8 and I16–I20 (E2
membership, G1–G7 from capture, order and siblings), every pin and D17 (Ex7,
fixtures (b), (e), (f)), and the step 4 inspections that `inspection`,
`retired_inspection`, `interval` and `retirement` record.
**Left to 4:** the copy and resolution (fixture 3), notices (g), access (4),
disconnect and reconnect, and review of a G8.

## Invariants

[`tests/common/check.rs`](tests/common/check.rs) judges them after the tests,
from the fake's true history, which the engine cannot read.

| Invariant | Checked by | Also |
| --- | --- | --- |
| No acknowledged revision is lost or changed; no Drive edit goes under an Aulora write without a record | `nothing_lost` | `head::ex1_…`, `late::*` |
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
- **Interleaved** ([`tests/interleaved.rs`](tests/interleaved.rs)): two or three
  engines, each with its own connections, on one database and two links that
  share a log. They stop before and after every provider call and commit, so
  also between an insert and its commit, and a seeded choice says who goes on,
  while others write, workers die and time passes. Each history has a database
  of its own, a standing worker does nothing at all, and one counts as waiting
  only when Postgres says it waits on the lock of one that stands: so a seed
  replays step for step, which a test checks. A run must also have reached
  everything in `REQUIRED`. 100 histories by default; `SIM_INTERLEAVED` sets how
  many, `SIM_FIRST` from where, `SIM_SEED=n` replays one. Each test runs five at
  a time; a long run of one test alone may set `SIM_THREADS=10`.
- **Simulation** ([`tests/simulation.rs`](tests/simulation.rs)): 1,000 seeded
  histories by default. `SIM_HISTORIES=10000` runs more, `SIM_SEED=n` replays one
  and prints its evidence. A full run must also have reached each outcome in
  `REQUIRED`.
- **Planted bugs** (`planted` feature, test builds only): the simulation fails
  for each of accepting U by content, resending after a lost reply, saving the
  cursor before its jobs, and trusting a pull's first head read. The interleaved
  one finds the lost edit when (a), (b), (c) and the early cutoff are taken out.

Run them with the [log's services](../README.md#run):
`cargo test --locked -p aulora-sync`.

## Choices where the documents were silent or in tension

Each takes the side that cannot lose a version or write to Drive on a guess.

- **Retry split.** “2 are reserved” is read strictly: at most 3 before the final
  chunk and 2 after it.
- **Deadlines before the pre-check.** A push job has 10 minutes from creation;
  the push deadline starts at the final pre-check.
- **A failed non-final chunk** ends that session and pauses. Only R5 resumes.
- **Interval not inspected** blocks pushes but not pulls, so that fixture (d)'s
  import of C off U still happens.
- **R12's cutoff for a pair made by a push** is the pre-check row, not the
  completion reply: a revision first seen between them is not proven older.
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
