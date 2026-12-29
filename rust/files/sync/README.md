# Drive sync engine · M0d slices 3a, 3b and 4

The server side of two-way Google Drive sync for linked Office files and PDFs:
links, the observation ledger, discovery through Changes, pull, classification,
in-place push with proven commit, session states, late completion, the later
head, the recovery of what a push displaced, and what follows when both sides
changed: the conflicted copy, notices, reviews and delivery. The rules are [the gate document][gate] and
[Two-way Drive sync][plan]; names such as R6 or K13 in the code are theirs.

**This is not an M0d pass, and nothing here has run against Google.** The
[Google adapter](google/README.md) has met a fake of its HTTP API only. The engine's
own tests use the [deterministic fake](tests/common/fake/mod.rs)
instead, built from the behaviour the gate document records and leaves open. Connecting an
account, jobs and commands are the server's ([`backend/src/files`](../../backend/src/files/drive.rs)),
and the screens are the clients'.

[gate]: ../../../docs/rust-redesign/drive-sync-gate.md
[plan]: ../../../docs/rust-redesign/architecture.md#two-way-drive-sync

## Design

| Part | Holds |
| --- | --- |
| [`rules`](src/rules/mod.rs) | Every decision as a pure function: session states and the fence (R0), completion and identity (R1–R3), what accounts for a revision (R12), where a capture hangs (R14, R15), pin counting and attribution (D17), classification and head order (R21, R23), digest matching and retirement (R7), budgets |
| [`store`](src/store/mod.rs) | The rows next to the log |
| [`engine`](src/engine/mod.rs) | The I/O: jobs, claims, provider calls, budgets |
| [`drive`](src/drive.rs) | The calls the plan allows. No `drives.list` and no delete of a file or a revision exists, and a pin can only be set. Permissions are changed only on a copy that Aulora made. Revision calls have no `supportsAllDrives` parameter to send |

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

**Checksums.** The engine never stores an MD5. As soon as Drive states one, or the
engine works one out, it becomes a keyed digest ([`tagged.rs`](src/engine/tagged.rs)).
D16 only asks whether two are equal, and equal MD5s have equal digests. Drive's own
IDs, versions, times and sizes stay readable, because the engine has to name them in
requests and order them.

The lock order is the [log's](../README.md#lock-order): gate, file head (and
holds under it), link rows by ID, then the rows of their copies, then that link's
jobs, then a Changes cursor, then objects and streams. A link row is always locked `FOR NO KEY UPDATE`.
`FOR UPDATE` would also stop the foreign-key check of whoever inserts a job for
the link, while the holder may be about to queue that same job: a deadlock.

## What accounts for a revision

Record order says nothing about which of two revisions is older: a listing
carries no version, and Drive may answer several head reads in a row from a stale
copy. So R12 has one invariant instead of a cutoff. At every commit, each
revision a link has ever seen is imported, one of our pushes', the original,
history at linking, older by E2, a candidate of a push interval, captured, or
**owed by name** as a `revision` item.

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
            closed once imported, a candidate, older by E2 or captured,
            or once a gap names it and it cannot be newer
```

*Older by E2* means seen as head only below the version that confirmed the pair,
and never between the base of one of our own pushes and that push's completion.
What was head in there, our write may have displaced.

A push that a pull follows is stopped again only by a revision nobody had seen,
or by a block, and a blocked link sends nothing. The push job's ten minutes bound
the rest. A head read never clears a revision that was only listed: a listing has
no version to compare with, and the read may be stale whatever its version. Its
capture does clear it: going over a revision whose bytes are in the log loses
nothing. So does Drive no longer having it, since a head is never deleted. A
failed pin or download does not.

**The reply to an upload is a claim.** It says which revision the upload became, and could name
another one. Then somebody else's version has the upload's bytes in the ledger, and is the one
that the upload displaced. So a revision counts as ours, and its bytes as kept, only once a
listing, a head read or `revisions.get` gives it the bytes of a session, and only as long as
retention has left the log the save of that session. Until then it is asked about like any other.
A reply's version still counts against a stale read, but at the same version a reading goes
before it.

A version that somebody brings back in Drive can expire together with the older save that has the
same content: it is kept as that save, and gets no time of its own.

## Recovering what a push displaced

```text
 owed: an interval, a late completion, a revision, an ID contradiction
      │
      ▼
 inspect (the link's claim) ── bracketed listing, digests matched
      │ one revision for each run, oldest first by E2
      ▼
 is it the head? ── yes ─▶ leave it to a pull, pin nothing
      │ no
      ▼
 revisions.get ── omitted from the listing? G1 ── three 404s over 11 min: G2, any other mixture: G3
      ▼
 pinned already? ── no ─▶ at least 180 pins? ── yes ─▶ G5
      │ yes                    │ no
      │                        ▼
      │              journal the intent, ask once ── refused: G3, or G5 at 200
      ▼                        ▼
 capture (its own claim) ── download, check MD5 and size ── refused: G4, wrong: G6
      ▼
 commit beside the head, off that push's P, judged under the link's lock
```

- **Two jobs.** The inspection runs under the link's claim, so that no pull
  brings a revision while a pin is spent on it. The capture runs beside pulls and
  pushes: it reads bytes that cannot change and moves neither the pair nor the
  head.
- **Where it hangs.** Off the base of the push whose interval it belongs to, on
  that push's own branch. It follows another capture only where E2 orders the two.
  Each thing that is not proven is a G7 beside the capture. The evidence is read
  again in the transaction that commits, so a drain that finishes during the
  download counts.
- **Attempts.** Three for each revision, 1 and 10 minutes apart, each a job with
  its own five retries. Then a durable gap, and sync goes on from U.
- **Links that only pull** pin nothing. Until a push may have written, nothing of
  Aulora's can have displaced a revision, so it stays owed by name. One that may be
  newer than the pair is captured all the same, because the first push waits for it.
- **While the sides differ** everything owed is captured, whether or not Aulora has
  written to the file: the person's decision is a write still to come, and may
  come after Drive's 30 days.
- **Pins.** The intent is journalled first. After any answer but a clear yes, the
  flag is read again before another request. A pin that follows an intent is
  `unattributed` for good, and nothing is ever unpinned or deleted: the `Drive`
  trait has no such call. The cleanup of D17 is behind the `synthetic` feature,
  for an adapter to made-up files only.
- **Held bytes.** P and the bytes that the push queued stay in the log until the
  inspection is over and its branches are resolved.

### What a busy file costs in pins

Measured in CI on 28 December 2026 over 600 synthetic files, each with 10 to 20
saves on one day, about half of them in Drive and those in quick series of one to
three ([`tests/ordinary.rs`](tests/ordinary.rs)):

| | |
| --- | --- |
| Pins on a file in its busy day | 6.0 on average, median 6, p95 11, most 16 |
| Such days until Aulora stops at 180 | 30 at the median, 16 at the p95 |
| Pins for a revision that Aulora itself had displaced | 66 of 3,611, or 2% |

The other 98% went to a save that the next save in Drive had displaced before any
head read saw it. Drive's replies do not tell the two apart. A listing has no
`version`, and the council ruled out times as proof. Refusing to guess is what the
gate asks for, and it uses up a busy file's slots in weeks.

**So the last 60 are a reserve.** From 120 on, a pin goes only to a revision that a write of
Aulora's may have displaced, or that holds up pushes (`store::is_reserved`). For the rest, a G5
`pin-reserve` is on record, and Drive has the version as it would without Aulora. The holder is
told once, when it begins. A revision counts as maybe displaced if it is a candidate of a push,
or if its time is near one: Drive may list it only after the push is over. The time only ever
speaks for a revision. One that is listed late *and* has a time far from every push gets no
place then, and its gap says so.

**No place is ever freed.** Drive refuses to clear the mark, so the only way is to delete the
version from its history for good. Nothing in Drive says who set a mark, so that could take a
version that somebody there marked to keep, or that of a person who has no account here. Our
own copy is only for whoever may read the file in Aulora, and a restore of an older backup
loses it.

How long the 60 last isn't measured yet. `ordinary.rs` now counts the pins that went to
candidates.

## When both sides changed

```text
 a pull finds an edit on both sides
      │
      ▼
 Drive's edit beside Aulora's head, on one branch in the log; the pair is frozen
      │                                            │
      ▼                                            ▼
 Drive goes on ─▶ the branch grows        one copy in Drive has Aulora's branch
 Aulora goes on ─▶ the head moves  ─────▶ brought up to date by ordinary pushes
      │
      ▼
 a person resolves the branch in the log
      ▼
 deliver: Drive's head is still the one they saw? ── no ─▶ a new decision
      ▼
 D16 push over that head, or nothing if Drive has the bytes already ── receipt
      ▼
 the copy is renamed ─▶ pair, divergence and halts move together
```

- **The pair is frozen**, and pulls go on along Drive's branch. A link's *frontier*
  ([`Link::against`](src/store/links.rs)) is the pair, or the tip of that branch
  while the sides differ. Everything that compares with Drive uses it.
- **The copy is a link of its own**, with its own pair, ledger, sessions and
  captures, so D16 holds for it without a rule of its own. Its ID comes from Drive
  and is journalled before the file is made, so there is never a second one. A later
  conflict takes the same file up again.
- **People see both links** while the conflict is open, since each can wait for somebody. The
  copy's says so (`is_copy`). Once somebody has decided, `links_of` leaves it out: it is
  stopped until the next conflict, and nobody can do anything about that.
- **One yes to new readers** counts for both, whichever link it is given on. Whoever reads
  the file reads the copy.
- **An edit of the copy** goes beside the head and stops the copy until a person has
  resolved it. The original's delivery waits for that too.
- **A delivery** checks under the link's lock, before each send, that the resolved
  branch still ends at the Drive revision the person saw. Its receipt is stored
  first. The pair moves only once nobody has to decide about the copy any more, and only then
  does the copy's name say that it is resolved. A name that Drive refuses for now is tried
  again every hour, and holds nothing up.
- **After the receipt nothing more is sent,** so a revision that may be newer doesn't keep the
  rest of a delivery waiting. It is the other way round: a pull takes in nothing newer before the
  pair has moved, and the end of the delivery queues that pull.

### Who may see the copy

It is made private, in the holder's own Drive, never beside the original: under
`drive.file` nobody can tell who sees a folder. Then it is shared with exactly those
who may see the original, direct, inherited and group grants alike, with the same end
and with at most writing ([`rules::sharing`](src/rules/sharing.rs)).

- Access is compared before any byte goes to the copy, when either file changes, when
  a grant ends, and every hour, also after the conflict is over. Removals come first.
- Equal means that a fresh listing shows it. Anything else withholds the copy, stops
  pushes to it and tells the holder. A permission that Aulora did not make is
  reported and left to a person.
- If the original's permissions cannot be read, or it is gone or in the trash, every
  permission Aulora made on the copy ends.

**A copy goes no further than its original may.** Whether the audience in Aulora is still
the approved one is asked under the link's lock before the copy goes on record, before each
chunk and once more before it becomes a link. If it isn't, the original stops for its
audience and there is no link of the copy. It goes on after an approval, with the same
file. The copy's link takes over the audience that was approved for the original, and never
the one of that moment, so a file that comes into a channel meanwhile needs the yes of
somebody who manages the workspace. What Drive has of the copy by then stays its holder's
alone. Aulora deletes no file in Drive, so it tells them that it can be there.

Drive does not end access to two files at once. Somebody who loses the original goes
on seeing the copy until Aulora has learned of it and acted, and the bound is **90
minutes**:

- Up to 60 minutes to learn of it (`LEARN_MS`). Changes mostly shows it sooner, and
  the hourly look finds what Changes does not show.
- Up to 30 minutes from then on to act (`ACT_MS`): the job in hand, the lease of a
  worker that died, and the look itself.

An end that was set on the original beforehand is on the copy as well, so there Drive
ends both at once, with no worker at all. From the moment Aulora has learned of a
change, nothing more is sent to the copy until the access is equal: a push settles it
before its pre-check and after its drain, and the fence refuses the final chunk while a
look is due or the last one failed. The bound does not hold while Drive does not answer,
refuses the removal or the grant is disconnected, or while no worker runs. A refused
removal withholds the copy and its holder is told.

[`before_linking`](src/disclosure.rs) has all this in words for the person who links a
file, with the permanent pins and what cannot be detected. The server shows it before
the first link, and takes the number from the same constants.

### Who is told

One inbox entry for each push and member, with every recovered version and each gap
as a line, once the push's inspection is over. The editor and the Drive author are
told, the author through a Drive account they have connected themselves. Whoever is
unknown, has lost access or cannot be reached is replaced by the grant holder, then
by whoever linked the file. The audit keeps whom each notice was meant for, whom it
reached and why. With nobody left, `status` says so. A conflict nobody resolves is
brought up daily.

The [`Inbox`](src/engine/notice.rs) is the server's. Putting an entry again under its
ID replaces it, which makes a replay after a crash harmless.

### What a person decides about a gap

- `review` ends the halt of a G8. It claims nothing about the write: the pair stays,
  and the next pull compares both sides as always. It is refused while what the write
  replaced is still being recovered. When the reviewed upload then shows up in Drive
  that is a record, not a second G8. Its bytes in one more revision are a new doubt.
- `supply` puts bytes that a person has where the capture would have hung, if their
  MD5 and size are the lost revision's. That takes a reading of it, and is looked at
  once more under the link's lock.
- `acknowledge` accepts a loss. The gap itself never changes.

### Disconnecting

`disconnect_preview` lists every link of the grant, with unsent saves, uncertain
uploads and shared copies. `disconnect` is refused if that list has changed since.
From then on the credential is not used, whatever was queued. `reconnect` takes the
same Drive account only, and brings back no file by itself: `repick` takes each one
that waits, checks it, takes a new Changes token and compares both sides. `resume`
does the same for a file that was in the trash, unshared, read-only or moved, and for one
whose content was refused or whose head went back: the next pull judges that again. An editor
may do that, but only the holder can let a link follow a file that was moved to or from a
shared drive: others may see it there, and what is saved goes there in the holder's name.
Who saw it before isn't recorded, so nobody can tell that they are the same people.

A server that ends connections in transactions of its own calls `grants_stop` and
`end_grants` instead, which do the same for all grants of a member. `connect` gives an
account that was connected before its old grant back, whatever its new reference is.

### Ending one link

`end_link` ends the link of one file for good. Whoever linked it, whoever's account it
uses and whoever manages the file (`Host::manages`) may do that, if they can read it.
Both files stay as they are. `status` shows them first what is still open (`Ending`): a
save that Drive does not have, an upload that nobody is sure of, a version that only
Drive has, a conflict, and the conflicted copy. They hand that back, and if more is open
by then, nothing happens and they look again.

- Drive is asked nothing more for the link, as after a disconnect. A push whose last
  bytes may have arrived ends in G8, and its editor is told to look in Drive.
- The conflicted copy's link ends with it. The copy stays in Drive, and so does who can
  see it. A copy that was just being made stays its holder's alone, and they are told that
  it can be there.
- Every version stays in Aulora, and a conflict can still be decided there. Its reminders
  end.
- Nothing brings the link back: no `retry`, `resume` or `repick`, and the database refuses
  it too. Whoever picks the file again gets a new Aulora file with a link of its own.
- The ledger, the digests, the gaps and the pins stay (RT6). A late upload of the old link
  that shows up under a new one is an ordinary change from Drive there.
- What the old link held for a push, a conflict or an inspection is let go, once a push whose
  last bytes had left is judged. An open conflict keeps its versions by itself.
- If somebody else ended it, the holder and whoever linked the file get a notice. It names
  the conflicted copy if there is one, since only its holder can still end who sees it.

## Whose turn it is

Jobs are taken in turn by the holder of the Google account, and by their time only among
those of one person. So one with hundreds of files holds nobody else up. Who may see a
copy comes before all else. The turns are in memory: each server has its own, and a
restart forgets them.

## Two workers and the ledger

A link's claim serialises its jobs, except a capture, which has a claim of its
own. A drain takes no claim, and a stale worker may still be writing, so observations arrive in the middle of another worker's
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

| State | Meaning | What closes it |
| --- | --- | --- |
| `active` | Pushes and pulls go on | |
| `blocked` | No pushes; pulls go on. Both sides changed, a copy's access that is not equal, a revision that may be newer than the pair, an uninspected interval, or an ID contradiction | The first closes when that revision is captured or gone, when it or a later one is imported, or, if it was once head, when a later head is another. An interval closes once an inspection has listed the file and each candidate is captured, imported or named by a gap. A contradiction closes with the next listing |
| `stopped` | Nothing moves: G8, lost access, the file gone or moved, a disconnected grant, content the log refuses, a version that a restore lost, a changed audience, a link that somebody ended | A person: `review`, `resume`, `reconnect` and `repick`, or `approve_audience` with the audience `status` showed an editor, refused if it has changed since. Each closes its own reasons and no other. Nothing closes the end of a link |

A notice is the reason of a paused job. It stays until a later job of the same
kind has ended or an editor asks for a `retry`, so a pull never silences a push.
A paused push says nothing more once the pair has reached the file's head
another way. A save that will not reach Drive by itself is therefore always in
the reasons or the notices.

Owed kinds: `revision`, `interval`, `inspection` (after a suspected late
completion), `retired_inspection`, `contradiction`, `delivery` (the conflicted
copy). `status` also lists the captures, every gap, and the pins: at least how
many exist, at most how many more Aulora will ask for, which are kept because of
Aulora, and a warning at 100 unpinned revisions. An editor's `retry` tries the
failed captures again. Their gaps stay.

## Schema

[The first migration](migrations/0001_sync.sql) applies on top of the log's, and the
others in that folder after it.

| Table | Holds |
| --- | --- |
| `drive_grants` | Holder and an opaque reference to the credential |
| `drive_links`, `drive_link_grants` | One authority per workspace, Aulora file and Drive file; the common pair, with the version that confirmed it; claim |
| `drive_halts` | Why a link does not go on, one row for each reason |
| `drive_observations` | The ledger. Only added to. A listing that says of a revision what the last one said adds nothing, so a link that nobody uses grows by its hourly head reads and not by its history |
| `drive_revisions` | One row per revision ever seen: first sighting, attribution, import, the interval it is a candidate of, annotation |
| `drive_imports` | `(link, drive file, remote revision)`, once |
| `drive_cursors`, `drive_jobs` | Changes tokens; queued work with deadlines and retry counters |
| `drive_pushes`, `drive_windows`, `drive_traversals` | The journal of a push, its pre-checks and timings, its complete listings. [`upload-windows.sql`](upload-windows.sql) reports the timings by size |
| `drive_sessions` | R0 and R7 facts. Never deleted; the URI is encrypted |
| `drive_gaps`, `drive_owed` | G1 to G8 with evidence, for good; what is still to be looked at, and each revision nothing accounts for |
| `drive_divergences` | Drive's side while both differ, and the receipt of the resolution |
| `drive_copies`, `drive_copy_grants` | The one copy of a link, and each permission Aulora made on it |
| `drive_notices`, `_items`, `_entries`, `_audit` | What was told, each capture and gap once, whose inbox has it, and why somebody else's does |
| `drive_reviews`, `drive_accounts` | What people decided about gaps; whose a Drive account is here |
| `drive_captures` | Each recovered revision, its branch, where it hangs and the evidence for that |
| `drive_pins`, `drive_pin_audit` | The journal of each pin, by Drive file, so that a new link finds it. A trigger refuses a better attribution. Why each pin stays |

## Cases

Each test below runs as `<name>::my_drive` and `<name>::shared_drive`.
`commit`, `late`, `head`, `changes` and `link` are the files
`tests/cases_*.rs` and `tests/link.rs`; access and budgets are in
`tests/access.rs`.

`workers` is `tests/cases_workers.rs`, the two-worker cases. `evidence` and
`control`, also `tests/cases_*.rs`, have a test for each finding of the review of
#159: what a link has seen and says about it, and what it lets go on.
`aftermath` is what is left once a push has ended. `capture` and `pins`, also
`tests/cases_*.rs`, are step 4.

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
| Ex1, I2, I3 | `head::ex1_a_window_revision_is_captured_off_p`, `ex1_variant_i3_a_proven_member_has_no_gap` |
| Ex2 a–d, I4–I6 | `head::ex2_a_…`, `ex2_b_…`, `ex2_c_…`, `ex2_d_…` |
| Ex3, I7, I8, fixture (d) | `head::ex3_d_a_later_head_is_imported_off_u`, `ex3_i8_a_member_later_by_time_is_still_captured` |
| Ex4 a–e (I9–I15) | `head::i9_…`, `i10_…`, `i12_…`, `i13_…`, `i14_…`, `i15_…` |
| I16, I17, I18, I20 | `capture::f1_i16_…`, `f2_i17_…`, `one_not_found_is_no_proof_of_a_loss`; `head::i18_…`; F3–F6 below |
| Ex7 a–f, RT1–RT7, RT5a–RT5e | `pins::rt1_ex7a_…` to `rt7_…`, rule tests in `rules/capture/tests.rs` |
| F1–F8 | `capture::f1_…`, `f2_…`, `f4_…`, `f6_…`, `f7_…`; `pins::f3_…`, `rt5a_f5_…`; F8 is K4 and K7 |
| Ex5 a–m | the K tests above; `commit::ex5k_…`, `ex5m_…` |
| Ex6 | the C tests and `changes::k_*` |
| Ex8 1–4 | `late::l3_…`, `l1_…`; 5–6 `l2_…`; 6′ K14; 6″ K7; 7, 7′ L5, L4; 8 `n_opus_stale_u1_displaces_b_which_is_captured_off_its_boundary`; 9 `ex8_step9_…` |
| Ex9, I21, I22, fixture (o) | `evidence::a1_…`, `a2_…`, `r12_…`, and both simulations |
| Fixture Sync 1 | `sync::ordinary_sync_*`, `link::*` |
| Fixtures (a), (b), (e), (f) | `head::a_ten_races_…`; F1–F8 above; `head::e_consecutive_pushes_have_a_branch_each`; RT1–RT7 and `pins::f_the_hundredth_unpinned_revision_…` |
| Fixtures (h), (i), (j), (k), (l), (n) | `head::ex2_…`; `head::i9_…` to `i18_…`; the commit cases; `changes::*`; `head::l_identical_content_…`; `late::*` |

| Fixture 3, pre-push divergence | `diverged::*` in `tests/cases_diverged.rs`, and `crash::death_at_every_point_of_a_delivery` |
| Fixture 4, access | `tests/cases_sharing.rs`, `tests/cases_window.rs`, rule tests in `rules/sharing/tests.rs` |
| Fixture (g), delivery of notices | `tests/cases_notices.rs` |
| Review of G8, supplied bytes, accepted loss | `tests/cases_review.rs` |
| Disconnect, reconnect and re-pick | `tests/cases_connect.rs` |
| Ending one link, RT6 with a new link | `tests/cases_end.rs` |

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
| A capture has Drive's exact bytes, hangs off the right P, and claims no order that E2 does not give | [`check/captures.rs`](tests/common/check/captures.rs) | `head::ex2_…`, planted bugs |
| No pin goes to a revision shown as the head, to one of Aulora's own, or without an intent | `pins_were_needed` | `pins::*`, planted bugs |
| Every gap is true of what the fake did | `gaps_are_true` | the F tests |
| In the end every revision that Drive showed is in the log or named by a gap | `recovered` | both simulations, `diverged::what_drive_displaced_is_kept_while_the_sides_differ`, planted bug |
| Whoever loses the original loses its copy within the bound; once Aulora has been shown it, nothing is given or sent before that | the fake, at every permission and final chunk; [`check/access.rs`](tests/common/check/access.rs) | `sharing::*`, `window::*`, planted bug |
| Sync goes on or stops visibly | `went_on_or_said_why`; `history::settled` | the deadline and budget tests |
| No call outside the plan; budgets hold across restarts | the fake's violations, `went_on_or_said_why` | the crash tests |

## Proof

What an attacker could try against linked files, and what stops them, is in
[its own list](../../../docs/rust-redesign/drive-attacks.md).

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
  and prints each step, each call to Drive, and at a failure the state. A seed's number
  means something only as long as the histories stay as they are, so a fault that one has
  found gets a case of its own. In up to one history of three the first replaced version
  that Aulora asks for is purged, unknown to three requests in a row, or can't be pinned.
  A full run must also have reached each outcome in `REQUIRED`.
- **Planted bugs** (`planted` feature, test builds only): the simulation fails
  for each of accepting U by content, resending after a lost reply, trusting a
  pull's first head read, committing a capture nobody verified, ordering captures by
  their times, pinning the head, and asking for a pin again unread. Each search starts
  at the seed that last showed the bug. Chance hardly ever meets the other two, so each
  has its shortest history: saving the cursor before its jobs
  (`changes::catches_…`: the link says that all is well for up to an hour while Drive
  is ahead), and taking a gap for the end of the doubt (`evidence::catches_…`: a push
  goes over an edit it knew of, once Drive's listing leaves that out). `StillGone`, which goes on
  taking a version for gone after Drive has shown it again, has one there too, and so
  has `ResumeUnchecked`, which goes on with an interrupted upload whatever the fresh check says. Each send is
  judged by what the ledger had when that send was recorded. Both simulations fail for R12's
  first rule, which took whatever was recorded before the send for older:
  once with an edit seen before the send, once with one first seen after the
  watch. The interleaved one also finds the edit lost without (a) and (b).
- **Everyday use** ([`tests/ordinary.rs`](tests/ordinary.rs)): a day of saves on
  both sides, then the end of the watches. It counts how often links end blocked
  or stopped, and fails if more than one in twenty do with no race. Of 600
  histories, 532 had no race and all ended active. Of the 68 with a race 66 did, and
  2 stopped as diverged. Before step 4 existed none of those 68 stayed active. It
  also counts [the pins](#what-a-busy-file-costs-in-pins).
- **Many links** ([`tests/many.rs`](tests/many.rs)): 50 linked files, changed on both
  sides in four rounds, and compared at the end with a list that the engine has no part
  in. Meanwhile Drive refuses 20 requests over its quota, breaks off a page, loses the
  cursor and two answers. `MANY_LINKS=1000` is the plan's number.
- **Long runs.** The workflow's `histories` job, started by hand, runs 5,000
  sequential and 2,000 interleaved histories, and 1,000 links on each kind of drive. Its `replay` job runs one seed and
  prints the evidence.

Run them with the [log's services](../README.md#run):
`cargo test --locked -p aulora-drive-sync`.

## Choices where the documents were silent or in tension

Each takes the side that cannot lose a version or write to Drive on a guess.

- **Retry split.** “2 are reserved” is read strictly: at most 3 before the final
  chunk and 2 after it.
- **Deadlines before the pre-check.** A push job has 10 minutes from when a worker
  takes it, checked before every payload send; the push deadline starts at the final
  pre-check. Whenever a job was due for a minute or longer and nobody had it, because the
  server was off or others were before it, that time is given back. What it goes by is
  read anew when it begins: the grant, the holder, the readers and Drive's head. After ten
  minutes in the queue the link says since when it waits, and so does the overview for owners. The largest file the log takes, 100 MiB, needs under three minutes
  of payload at the gate's 1 MiB/s.
- **A failed non-final chunk** ends that session and pauses. Only R5 resumes.
- **Interval not inspected** blocks pushes but not pulls, so that fixture (d)'s
  import of C off U still happens.
- **One 404 proves nothing.** G2 needs three, over at least 11 minutes, with the
  file in reach each time and with no other failure and no sighting among them. Any
  other mixture is G3, which keeps the doubt. If the revision is seen again, it is
  wanted again.
- **A minute's grace** before a pin is spent on a revision that was only listed.
- **G3** also covers a pin state that cannot be read, **G4** a file too large for
  the log, and **G6** bytes that the log refuses.
- **The pair moves once U is proven,** also if Drive has moved on from it. The gate
  proved U to have been the head with those bytes. What came after it is an ordinary
  pull, as in D16 step 6.
- **A copy beside the original** is never made, even where the holder could.
- **An owner or organizer of the original** gets writing on the copy.
- **A copy that is gone** is not made again, and holds up no resolution.
- **One G8 for a push under review.** A second match starts the inspection and is
  noted on its revision.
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

- Google itself. How it behaves where its documentation is silent, assumptions A1–A15
  among it, is [owed live](google/README.md#owed-live).
- The interleaving switches only at probe points: statements of one transaction
  between two of them run together, and in-window head reads are not a place to
  switch. At most one worker waits for a lock at a time, because Postgres does
  not say which of two is next. All workers share a process.
- A worker paused between recording a send and making it, for longer than the
  request's deadline and margin, can still commit after a takeover (I19). The
  fake counts it as a stale write that the engine has to notice.
- Linking only imports a picked file as a new Aulora file. Files the app creates,
  and linking an existing Aulora file, need `files.create` or a later decision.
- Who manages the workspace, and whether a file is in a channel, the server says
  (`Host::agrees`, `Host::manages`). A disconnect does not revoke the token at Google: the
  connection service does that.
- An author who cannot be matched to a member is only ever replaced by the holder.
  The two never learn of each other.
- Whole files are held in memory, several copies at a time.
- Many links, many workers and Drive quotas per project are not load-tested.
  One worker takes one job at a time.
- The ledger is read whole for each proof, and grows without bound.
- Two links to one Drive file can each count 179 pins and both ask for one. That takes one more
  of the 20 places that Aulora leaves free, as somebody's own pin at that moment would.
- A revision whose every head read is stale can be pinned although it is the head.
  Nothing is lost, and the pin was not needed. The next pull then imports it as
  well, so its bytes are in the log twice.
- A displaced revision that no reply ever names cannot be recorded (I19). Nor can
  one that only a process which then died was told of, until Drive shows it again.
- An edit made while the file is being linked is taken for history if the listing
  shows it, its client gave it a time no later than the original's, and every head
  read up to the first push is stale (R12, rule 3). It then goes unrecorded.
