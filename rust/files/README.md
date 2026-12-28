# File revision log, Office edits and PDF highlights · M0d slices 1 and 2

The server's authoritative log for Office files and PDFs: concurrent saves,
immutable encrypted objects, collection and restore. The specification is
[Authoritative Office and PDF revisions][plan]. It is a library with no HTTP
layer and no UI.

The [`aulora-documents`](documents/src/lib.rs) crate makes
[targeted edits to Word, Excel and PowerPoint files](#targeted-office-edits),
and [`aulora-pdf`](pdf/README.md) reads PDF pages and adds
[highlights](#pdf-highlights), ink and comments. [`aulora-plain`](plain/README.md)
edits images, text, Markdown, CSV and code. [`aulora-drive-sync`](sync/README.md) is the
first part of two-way Google Drive sync, run only against a fake of Drive.

The owner authorised starting this server work before Checkpoint B
([decision of 23 December 2026][decision]). Checkpoint B stays open and nothing
here counts as an M0d pass.

This crate is a workspace of its own with its own lockfile and CI, so that its
tests run without the rest of the server. The server uses it as a library:
[`rust/backend/src/files`](../backend/src/files/README.md) mounts the log and Drive
sync as one of its modules.

**The host.** Who may use a file, how a name is stored and who is told of a change
is not the log's to say. It asks a [`Host`](src/host.rs), inside its own
transactions. With the default feature `standalone` that is the benchmark server's
members and sessions with a list of grants, on which the tests here run. The 2.0
server turns the feature off and brings its own. Both apply the same
[tables](migrations/0001_files.sql), whose names all start with `file`, because
they share a schema with every other feature of the server.

[plan]: ../../docs/rust-redesign/architecture.md#authoritative-office-and-pdf-revisions
[decision]: ../../docs/rust-redesign/architecture.md#m0d-early-start-23-december-2026

## Run

The tests need Postgres 17.11 with a role that may create databases, and MinIO
or another S3-compatible store. Without them every test fails; none skips. Use
disposable containers: each test creates a database and a bucket, and a failed
test leaves both behind.

```sh
export AULORA_FILES_DATABASE_URL=postgres://postgres:fixture@127.0.0.1:55433/postgres
export AULORA_FILES_S3_ENDPOINT=http://127.0.0.1:59000
export AULORA_FILES_S3_KEY_ID=fixture AULORA_FILES_S3_SECRET=fixture-secret
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo deny --config ../deny.toml check licenses
```

Without `--workspace` Cargo tests only the log. `cargo test -p aulora-documents`,
`-p aulora-pdf` and `-p aulora-plain` need no services. `-p aulora-drive-sync` needs
both. CI runs each of those engines in a job of its own.

`./fuzz.sh ENGINE SECONDS` runs an engine's fuzz targets with a nightly compiler
and `cargo-fuzz`. [CI](../../.github/workflows/rust-files-fuzz.yml) gives each a
minute on a pull request and an hour twice a week.

[The workflow](../../.github/workflows/rust-files.yml) has the pinned images and
`docker run` lines.

`Cargo.lock` lists `rsa`, as the root lockfile does, through an optional driver
that no feature here enables. It is never built.

## Schema

[The migration](migrations/0001_files.sql) applies on top of the server's, and then
[that for every kind of file](migrations/0002_any_file.sql).
Times are milliseconds from an injected clock.

| Table | Holds |
| --- | --- |
| `files` | A file's workspace, format, and its name as the host stores it |
| `file_losses` | Versions whose bytes a restore couldn't bring back |
| `file_grants` | Who reads and who edits. The host's: [standalone.sql](migrations/standalone.sql) here, and a table of the server's own there |
| `file_objects` | Every key ever staged: owner, save ID, the grant it needs, the command it may serve, digest, lease and state. Never deleted |
| `file_revisions`, `file_parents` | Immutable history. A trigger refuses updates and deletes |
| `file_object_refs` | The revisions whose bytes are retained |
| `file_heads` | One head and generation per file; the row every change to that file's log locks |
| `file_conflicts` | A stale-save branch: fork point, tip, and the resolution that closed it |
| `file_receipts` | `UNIQUE (file_id, save_id)`, versioned payload digest, stored result |
| `file_streams`, `file_events` | Per-file sequence and events |
| `file_jobs` | Stale-editor alerts |
| `file_expiries`, `file_holds` | Retention log; protection hooks |
| `file_gate`, `file_backups` | Restore switch; backups in progress |

**Digests.** Nothing in the database says which document a file is, not even to
somebody who has that document. Every stored digest is an HMAC under a key that the
host keeps (`KeyProvider::digest_key`): of a revision, a stage, a command, and in
[sync](sync/README.md) of Drive's MD5s. They are only ever compared with each other,
so none has to be readable. The key is random, made once and never replaced. The host
seals it like any other secret, so a rotation of its root key seals it again and
leaves the digests as they are. Three things still show: a file's length, that two
files hold the same bytes, and for backups the plain digest of each *sealed* object,
which a fresh nonce makes different every time.

## Log invariants

Each line claims what its test exercises and no more.

| What the test shows | Test |
| --- | --- |
| Over ten forced races, five each way: one head advance, one sibling off the base, both digests and bytes, one alert to the loser; then resolved with both parents | `races::ten_forced_races_keep_both_versions` |
| A resolution naming an old head or old tip is `Moved`, as is a second resolution of one conflict; a sibling's own child leaves the head alone | `races::resolution_is_guarded_by_both_tips` |
| "Keep both" keeps the chosen side, forks the other, grants only the list given, and replays without uploading | `races::keep_both_forks_the_other_version` |
| A fork to a taken ID, without the actor as editor, or naming another workspace's member adds no file and leaves the conflict open | `races::keep_both_refuses_a_taken_file_and_unconfirmed_access` |
| A save and a resolution, each taking the head first once: the later one is `Moved` or becomes a sibling | `races::a_save_and_a_resolution_serialize_per_file` |
| A repeated create or save returns its receipt without uploading, including after session renewal | `receipts::a_replay_returns_…`, `…after_session_renewal…` |
| The same save ID with other bytes, base or member is `Reused` | `receipts::a_reused_save_id_…` |
| A new command under an old epoch is `Expired` while an old receipt replays | `receipts::an_old_retry_epoch_only_replays` |
| Two publishes of one command, one waiting on the other's receipt, make one revision | `receipts::a_concurrent_duplicate_waits_…` |
| A save whose upload failed returns its committed twin's receipt | `receipts::a_failed_upload_reports_its_committed_twin` |
| A connection cut at `COMMIT` reports done, failed or `Unknown` according to what the server did | `receipts::a_commit_…` (3) |
| Killed before commit: nothing; after commit: one of each, and a replay uploads nothing | `crash::death_before_commit`, `…after_commit…` |
| Revisions and parents refuse `UPDATE` and `DELETE` | `receipts::history_is_immutable` |
| A locked commit beats collection; a claim beats publish and renew; an expired stage neither publishes nor renews; a renewed one publishes | `storage::a_locked_live_commit_…`, `…collection_beats…`, `…expired_unclaimed…`, `…renewed_lease…` |
| A lease lost during upload is replaced by a new key | `storage::a_lease_that_ends_during_upload_is_replaced` |
| A failed or corrupted upload publishes nothing and is collected | `storage::a_failed_or_altered_upload_…` |
| Only its owner publishes a stage, and only for the command it was made for (changed base, format or save ID) | `storage::another_member_…`, `upload::a_stage_publishes_only_its_own_command` |
| A never-uploaded stage, a stage for other bytes and an already live object are refused | `upload::a_never_uploaded…`, `…another_digest…`, `…already_live…` |
| A second upload changes nothing; the store refuses overwrites; a lost answer is checked and accepted; another object under the key is not | `upload::a_repeated_upload_…`, `…refuses_to_overwrite`, `…answer_was_lost…`, `…under_the_key…` |
| A failed delete, a late upload and deaths before upload, after upload, after a claim and during deletion are all cleaned up | `storage::a_failed_delete…`, `…late_upload…`, `crash::death_*` |
| Expiry lined up behind a new branch or a released hold judges by what that committed, on a padded database. These two fail without the generation bump | `expiry_races::a_branch_that_just_opened_…`, `…a_hold_just_released_…` |
| Behaviour checks, which also pass without the bump: expiry behind a grown branch, a resolution, a new hold or another expiry | the other four `expiry_races` |
| An unresolved branch and its base survive expiry; after resolution they go and shared bytes stay | `retention::an_unresolved_branch_keeps_all_it_needs` |
| Retention under 30 days is refused; without retention nothing expires; 30 days from supersession | `retention::short_retention_…`, `…kept_unless…`, `…before_thirty_days` |
| Each kind of hold keeps bytes until released | `retention::holds_protect_…` |
| Nothing is claimed or deleted during a backup; one that starts between two deletions waits for the first and stops the second; a closed gate or a backup stops a sweep or a collection already under way | `retention::nothing_is_deleted…`, `…after_a_claim…`, `…waits_out_one_deletion…`, `…gate_closed_after…`, `…sweep_rechecks…` |
| A database copy and later bucket copy restore every referenced key and digest; a missing, flipped or swapped object is refused and writes stay off | `restore::every_referenced…`, `…missing_key_or_altered…` |
| A restore voids stages whose leases are still live, no state change brings them back, and it refuses without the operator's mark | `restore::a_restore_ends_every_stage…`, `…live_system…` |
| Killed as it starts, after verifying or as it commits, a restore leaves the gate closed and can be rerun | `crash::death_*restore*` |
| Outsiders get `Denied` from reads and writes of real and missing files; a viewer reads and cannot write | `authorization::outsiders_…`, `…viewer…` |
| Unauthorized saves and creates answer alike with or without a receipt and under an old epoch; bad access lists answer alike for taken and free IDs | `authorization::an_unauthorized_replay…`, `…member_errors…` |
| Alerts follow workspace and grant; a former editor, or a fork without its source grant, cannot renew or upload | `authorization::alerts_…`, `…former_editor…`, `…fork_stage…` |
| Revocation between staging and publishing stops it; one during a commit waits for it; a byte stream stops at its next chunk | `authorization::access_revoked…`, `…revocation_during…`, `…byte_stream…` |
| Eleven state-changing operations return `Closed` behind a closed gate | `authorization::a_closed_gate_stops_every_change` |
| Two readers get each event once in order; a denied observer gets none; a revoked reader stops; a fork announces both files | `streams::*` |
| Bytes are bound to key, file and digest, and an altered envelope fails | `crypto::tests::*` |
| An object is sealed in segments of 1 MB. None opens in another place, a missing one is noticed, and no other form is read | `crypto::tests::no_segment_…`, `…every_length_…`, `…in_one_piece_…` |
| `parts` gives any range with one segment in memory, and stops at its next one when access ends or the store holds something else | `parts::*` |
| Version 1 of the payload encoding is pinned | `payload::tests::version_one_never_changes` |
| Listed keys are exact, foreign keys are reported and kept, and a repeated cursor ends the listing | `listing::*` |
| Each format's synthetic package is accepted and mismatched, hostile or oversized ones are refused | `input::*` |
| What isn't what somebody takes it for is kept as what its bytes say, or as `other`, which nothing opens | `format::a_new_file_is_what_its_bytes_say` |
| A `Default` types the main part unless an `Override` does; a second of either is refused | `opc::a_default_types_…` |
| The main part is the one the relationships name; two, external, escaping or missing targets are refused | `opc::the_main_part_is_…` |
| Only a short blank tail may follow the archive, and it is stored as sent | `opc::only_blank_bytes_…`, `…trailing_bytes_…` |
| Closing the pool is not held up by the wake-up listener | `streams::closing_the_pool_…` |
| A save ID that committed another payload settles as `Reused`, the same payload as its receipt | `settle::another_payloads_receipt_…`, `…a_twins_receipt_…` |
| An attempt that lost its key finds the committed twin; settling with no connection gives `Unknown` | `settle::an_attempt_without_its_key_…`, `…settling_gives_up…` |
| A `Create` over an existing file answers a non-editor `Denied` whatever its save ID or list; the creator's replay outlives a listed member | `authorization::a_create_over_a_file_…`, `…creators_replay…` |
| A restore run superseded by a finished run or a new mark changes nothing | `restore::a_restore_another_run_…`, `…marked_anew…` |
| A lease that ends during a wait for the row is not renewed, verified or published | `leases::*` |
| A grant lost during an upload stops verification | `upload::a_grant_lost_during_the_upload_…` |
| Under a `REPEATABLE READ` default, a backup committing during the wait still stops claiming and deletion | `retention::a_repeatable_read_pool_…` (2) |
| A file whose retries run out is skipped and reported; other failures surface | `retention::a_busy_file_is_skipped_and_reported` |
| Keys of our shape without a row are reported and left | `listing::keys_without_a_row_…` |
| A second end record, disagreeing headers, a part that is not one complete root and a moved prefix are refused | `strict::*` |

## Commands, identity and access

- **File IDs** are 32 lowercase hex digits: 128 random bits the caller mints.
  Save IDs are 1 to 64 letters, digits, `-` or `_`.
- **The payload identity** of a command is a hand-written, versioned encoding of
  the member, the command and the digest of any bytes it brings. The retry epoch
  is left out, so a retry after a session renewal finds its receipt. A new
  command still needs the current epoch.
- **A stage serves one command.** Its row holds that payload identity, and only
  an exact match publishes it.

**What an unauthorized caller can learn.** Reads, saves, resolutions, replays
and subscriptions answer `Denied` alike for a file that does not exist and one
the caller may not use, whether or not a receipt exists. Input errors (size,
ID shape, names, the access list, the content check against a declared type)
do not depend on whether an ID is taken. `create` and "keep both" are the
exception that cannot be removed: they succeed on a free ID and answer `Denied`
on a taken one, and a `create` under an expired epoch answers `Expired` for a
free ID. So a member can test whether one exact ID is taken. Finding an ID that
way means guessing 128 random bits; it confirms only an ID already known. For an
existing file, a `Create` from anyone but its editor answers `Denied` whatever
else is wrong with it.

**Accepted limit:** revision, conflict and alert IDs each come from one sequence
for the whole instance, so a member can estimate from the IDs they see how much
is written elsewhere.

**Uncertain outcomes.** If the connection fails during `COMMIT`, claiming the
receipt again waits for that transaction and reports what it did: the receipt
only if it names this command's payload, `Reused` if another's. It waits five
seconds for the transaction and ten in all, getting a connection included, and
then answers `Unknown`: retry with the same save ID. When
an attempt fails for another reason but its twin committed, `create`, `save` and
`resolve` return the twin's receipt. The low-level `publish` settles only its own
`COMMIT`.

## Lock order

Every commit runs at `SERIALIZABLE` and retries serialization failures and
deadlocks up to ten times with jitter and the same IDs.

1. The receipt: `(file_id, save_id)`.
2. The gate, shared.
3. Policy and resource rows: `sessions`, `members`, `files` (inserted here for a
   new file), `file_grants`.
4. `file_heads`, by file ID. Taking it bumps `generation`. `file_conflicts` and
   `file_holds` are only changed under it.
5. Link rows, by ID: [`drive_links`](sync/README.md#schema), then a link's
   `drive_jobs`, then `drive_cursors`. A transaction that only adds to a link's
   [ledger](sync/README.md#two-workers-and-the-ledger) takes the gate and then
   the link, before its first row.
6. `file_objects` rows, by ascending key.
7. `file_streams`, by ascending `(workspace, stream_id)`.

The rows a command needs are known from its input, so the set never expands.
Rows that nobody else can see yet (a new file's head, its revisions) are
inserted where convenient. Expiry, holds and releases take the gate, the head,
then objects. Collection, each deletion and `begin_backup` take the gate, one
advisory lock, then objects; they run at `READ COMMITTED`.

### What a statement saw

**Under `SERIALIZABLE` or `REPEATABLE READ` the snapshot is taken by the first
query, before any lock wait. Waiting for a lock does not refresh it.** So a lock
protects what you then read only if one of these holds:

- the row locked is one that every writer of that data *updates*, so the waiter
  fails with a serialization error and retries. That is `file_heads.generation`:
  `lock_head` is an `UPDATE`, never `SELECT … FOR UPDATE`, which lets a waiter
  through when the holder changed only other tables;
- or the transaction is `READ COMMITTED` and reads in a statement *after* the
  lock, which sees what the holder committed. It must say so, through
  `tx::read_committed`: the pool's default may be stricter.

A time compared with a locked row is read after the lock is held.

A new "lock, then read" path must say which of the two it uses.

## Stages and claims

```text
          upload verified        publish (commit)
 staged ─────────────────▶ verified ───────────────▶ live ──┐ last ref expired,
   │                          │                             │ then backup period
   ├──── restore ─────────────┴──────▶ void                 │
   └──── lease expired ───────────────▶ claimed ◀───────────┘
                (void and expired stages)  │ store delete succeeded
                                           ▼
                                        deleted   (tombstone, swept for late uploads)
```

A trigger refuses any other transition, so no state is ever left backwards.

- A stage row commits before its upload, under a fresh random key.
- A lease is judged by the clock as it reads once the row is locked, when
  renewing, verifying and publishing. Verification checks access again.
- `upload` first checks the bytes against the stage, the lease, the state
  `staged` and that the actor still has the access that staged it: editor on the
  file (for a fork, the source), or membership for a new file. `renew` needs the
  same.
- The `PUT` carries `If-None-Match: *`, so no key is ever overwritten. Whatever
  the store answers, the object is then read back, decrypted and checked; only a
  match marks the stage verified.
- A lease is live while `now < lease_until`. Only a live lease renews. An expired
  one is retried under a new key.
- Publishing and claiming both lock the row. A commit that holds it wins,
  because collection skips locked rows. A claim that committed first wins,
  because a claimed row is never publishable again.
- A claim is durable: deletion happens after commit and is retried until it
  succeeds. `collect` claims at most 100 objects a call. Each deletion rechecks
  the gate and the backups under the lock `begin_backup` takes, and holds it
  through that one request.
- `sweep` and restore list `o/` only; nothing else in the bucket is looked at.
  Under `o/` they act only on keys of our own shape, 32 hex digits, and report
  any other and leave it. `sweep` also reports, as `unknown`, keys of our shape
  that no row knows, such as an upload landing after a restore listed the
  bucket. It neither adopts nor deletes them: on a restored database that nobody
  marked, needed objects would look the same.

## Retention, backup and restore

Nothing expires unless the policy sets a retention of at least 30 days. A
revision's 30 days count from when its first child appeared (from its own
creation if it has none), so a long-lived head is not expired the moment it
moves. A revision on an unresolved branch, that branch's base, a head and a held
revision never expire. Expiry deletes the reference and logs it; the revision
row stays. A file still conflicting after every retry is skipped and listed in
`busy`; the run goes on and the next one tries again.

`hold` and `release` are the protection hooks for open sync gaps, common bases
and pending deliveries. Nothing calls them yet.

A backup is `begin_backup`, the Postgres snapshot, the bucket copy, then
`finish_backup`. While any backup is unfinished nothing is claimed or deleted.
Encryption keys are backed up separately.

To restore, **before any server connects** run `mark_restored`, then
`verify_restore`. The mark is the operator's statement that this database is a
restored one; without it `verify_restore` refuses, so it cannot end a running
backup on a live system. The mark closes the gate. Verification checks every
referenced object, then, in one transaction, makes the snapshot's stages `void`,
adopts unknown objects as `void`, ends the snapshot's backups and reopens the
gate. If objects are missing or altered it changes nothing and names all of them in
`Losses`. `accept_losses` takes the keys that the operator gives up, does the same, and
opens the gate if no other loss is left. The versions that had those bytes are then
`lost` for good: their rows stay, reading them says `Lost`, and anybody can save over
them. After a death part way the gate stays closed, and it can be run again. Each mark is a new generation, and a run that finds the
gate reopened or marked again changes nothing. Nothing detects a restored
database by itself.

### The gate

While closed, `stage`, `upload`, `renew`, `publish`, `expire`, `collect` and each
deletion, `sweep`, `hold`, `release`, `begin_backup` and `finish_backup` return
`Closed`. The deliberate exceptions: `migrate`; `mark_restored` and
`verify_restore`, which operate the gate; and `revoke_grant`, because access must
be removable at any time. Reads and replays change nothing and stay open. An
upload admitted before the gate closes can still send its `PUT` after it closes;
verification is then refused and nothing is published.

## Type check

A PDF must start with `%PDF-` and hold `%%EOF` in its last kilobyte.

For an Office file it reads the ZIP end records, ZIP64 included, and refuses
more than 10,000 entries or a directory over 4 MiB before reading any entry. Up
to 4 KiB of NUL and ASCII whitespace may follow the end record, since some tools
append a newline; the bytes are stored as uploaded. It refuses anything else
there, a second end record after the chosen one, duplicate names, overlapping
entries, encrypted entries, a local header whose name or method differs from the
directory's, or whose flags or sizes differ when no data descriptor is used, a
directory that does not end where its end records start, and bytes in front of
the first entry. The one difference let through is the UTF-8 name flag of an
ASCII name, which real workbooks have.

The main part is found as OPC says: `_rels/.rels` must hold exactly one
`officeDocument` relationship (transitional or strict), internal, naming a part
inside the package without empty or dot segments. Its type is its `Override` in
`[Content_Types].xml`, else the `Default` for its extension, compared without
case; either declared twice is refused. That type must be the declared format's
main type, which templates and macro-enabled files do not have. Each of the two
parts must be one complete XML root, without a DTD. The check returns the main
part's name, which the editors use. It runs on a blocking thread, outside any
transaction. The ZIP reader, the OPC reading and this check live in
`aulora-documents`, so that there is one of each.

**It is not a decompression limit.** Only those two parts are inflated, each
capped at 1 MiB. The other entries' sizes are only what the package declares,
and their checksums are not read. Extra fields other than ZIP64, timestamps and
whatever follows a data descriptor are not compared. Every parser that opens a
package must cap the actual bytes it inflates, per part and in total, not trust a
declared size, and check each part's CRC. [The editors](#limits) do.

### Trying it on a corpus

The check can be run over files of your own. It reads a list of paths, one a
line, from `AULORA_FILES_CORPUS`, or from a file when the value starts with `@`
(one environment value holds at most 128 KiB). The extension gives the declared
type. Keep third-party files out of the repository.

```sh
find "$corpus" -type f | grep -iE '\.(docx|docm|dotx|dotm|xlsx|xlsm|xltx|xltm|pptx|pptm|potx|potm|ppsx|ppsm|pdf)$' > /tmp/list
AULORA_FILES_CORPUS=@/tmp/list cargo test --release --locked -p aulora-documents --lib \
  print_verdicts -- --ignored --nocapture
```

Result on 1,822 files: `test-data` of [Apache POI](https://github.com/apache/poi)
at `a621a6d00469` and `test/pdfs` of
[pdf.js](https://github.com/mozilla/pdf.js) at `720481433193`. 1,723 were
accepted and 99 refused. A separate reading with Python's `zipfile`, the
relationships and the content types found no valid document among the refused.

| Refused on purpose | Files |
| --- | --- |
| Fuzzer cases | 38 |
| Template and macro extensions | 29 |
| Encrypted or legacy binary (OLE2) under an Office extension | 9 |
| PDF without its header or end marker | 7 |
| Template, macro or slideshow type under a plain extension | 6 |
| Damaged, truncated or incomplete packages | 6 |
| Duplicate entry names | 2 |
| An entity-expansion attack, and a theme package named `.docx` | 2 |

Two accepted files are fuzzer cases with a bad checksum in a part this check
does not inflate. Of the 31 packages that say LibreOffice wrote them, the one
refused is `xlsx-corrupted.xlsx`.

## Targeted Office edits

[The model a client edits with, undo and structural edits](documents/README.md)
build on what follows.

`aulora-documents` takes a package's bytes and returns new ones. It has no
database, network, clock or async code.

```rust
let document = Document::open(Format::Xlsx, &bytes, Limits::default())?;
let outline = document.outline()?; // addresses and what each holds
let applied = document.apply(&[edit])?; // bytes, changed, removed, stale_caches
```

**This is not an M0d pass.** Word, Excel and PowerPoint have not opened any of
these files.

### What an edit may do

| Format | Edit | Address |
| --- | --- | --- |
| Word | Replace a range of one paragraph's text | Paragraph number in the body, tables included |
| PowerPoint | The same, in a shape or table cell | Slide in presentation order, shape, paragraph |
| Excel | Set a cell to a number, text, boolean, formula or nothing | Sheet name and cell |

All edits in one call are made or none. Their addresses and guards refer to the
file as it was. A text edit carries the **whole paragraph** the caller saw, which
also guards an insertion, and a cell edit the value or formula. Offsets count
Unicode scalar values; a tab, a break and anything that is not text count one
each, the last read as U+FFFC. A refusal is one of a fixed set of messages and
carries nothing from the file.

### How a package is rewritten

- Every entry that is not edited keeps its local header, compressed bytes, extra
  fields and directory record; only offsets and the end records move. The
  archive comment and a blank tail stay.
- An edited entry keeps its name, place, time, attributes and method. It loses a
  ZIP64 field and a data descriptor, since its sizes are now known.
- Inside an edited part, byte ranges of the original XML are replaced. Nothing is
  parsed and written out again. Names are matched by namespace, transitional or
  strict.
- Edits that change nothing return the original bytes.
- Before returning, the result is opened again: type check, every untouched
  entry's bytes compared, the changed set equal to the declared one, edited parts
  parsed, and the outline equal to what the edits meant.

### Word and PowerPoint

New text goes into the run where the range starts, or the run before the point
for an insertion; other runs only lose what the range covered. `w:t` gets
`xml:space="preserve"` when the text has a blank at either end. **New text may
not hold a tab or a line break**, which are elements of their own, or any
character XML 1.0 cannot hold.

A range may not cross a field, a tracked change (a formatting change included),
a drawing, a note or comment reference, a tab or break, math or any element not
understood. Of content controls only plain and rich text ones can be edited, and
not when locked, data-bound or showing their placeholder: a checkbox, drop-down
list, combo box, date, picture, citation, bibliography, equation, group, entity
picker or building block holds something the control records or that isn't
typed. A combo box does take typed text in Word; it is locked all the same,
since it also records the value last chosen. A Word document with tracked changes switched on or protection
enforced is refused, as is a presentation with a modify password. A table row or
cell marked inserted, deleted or merged under tracking is locked too.

**Where an edit is allowed because something is absent, compatibility markup
means "can't tell".** A setting, password, merge, protection or shape lock counts
wherever it stands, among the alternatives of `mc:AlternateContent` too. A
content control whose properties hold alternatives is locked. A field mark among
alternatives locks the text after it unless each alternative holds both ends. A
workbook is refused if alternatives stand in its sheet or name lists, shared
strings, a table, a pivot table, a cell or a relationships part. Styles holding
any unlock no cell of a protected sheet, and a calculation chain holding any is
removed. No corpus file is refused or locked anew by these.

Paragraphs inside text boxes and `mc:AlternateContent` have no address. Headers,
footers, notes, comments, slide notes, layouts and masters cannot be edited.

### Excel

**Text is stored inline** (`t="inlineStr"`), so that setting one cell cannot
change another that shares a string, and only sheet parts change. Text starting
with `=` stays text; tabs and newlines are allowed, a carriage return is not. A
new cell takes its row's or column's format. `dimension` is widened only if a
value falls outside it.

A new formula must parse, use only functions on a fixed list with a count of
arguments that function takes, and name only sheets and defined names the
workbook has. An array constant holds signed numbers, text, booleans and errors
in rows of equal length. Text constants are at most 255 characters. Table and
external references are refused, as is a comma inside plain parentheses.

Where Excel takes only a reference, as in the ranges of `COUNTIF` and `SUMIF`,
the argument must be a cell, a range, a defined name, `#REF!`, or a call that
gives one: `OFFSET`, `INDIRECT`, `INDEX`, and `IF` or `CHOOSE` when every result
is a reference.

**Not checked in a new formula:** a value of the wrong type anywhere else, such
as text where a number is needed, which Excel evaluates to an error rather than
repairing; data validation on the cell; circular references, direct ones
included; and a result too long for a cell.

A number must be nought or between 2.2250738585072014e-308 and
9.99999999999999e307 in size. Very large and small ones are written with an
exponent, and `-0` as `0`.

Refused: a cell whose formula can't be stated; a cell hidden in a merge; a table's header, or a totals cell its
definition sets; any cell of an array, data table or spill; the master of a
shared formula; a pivot table's cells; a locked cell of a protected sheet; a
workbook with a write-reservation password; values the file cannot hold.

#### Stored results

The rule: a formula that depends on a changed cell loses its `<v>`, directly or
through others, across sheets, ranges, whole rows and columns, spans of sheets,
defined names and table references. Nothing is evaluated. A formula **whose
inputs cannot be named** is taken to depend on every change: volatile functions,
`INDIRECT`, `OFFSET`, external references, a `:` that joins anything but two
corners, any function not on the list, a formula holding `_xHHHH_`, one the
reader can't state, and anything it does not understand. So is every dynamic
array and every array formula showing `#SPILL!`, since a blocked spill changes
when what blocks it goes, every reader,
array formulas included, of where one could spill to or of an array range with
cells the sheet does not list, and every formula left once `Limits::references`
is spent.

`LOOKUP`'s result range is read at the length of the range it searches, both
down and across. A table reference is narrowed to columns only when its brackets
read plainly, any item is one Excel defines and each name means one column;
otherwise it takes the whole table,
and it always takes all of its rows.

**What shows this is not a proof.** It is the cases in the tests, random columns
of formulas checked against a separate model, and one edit per corpus workbook
recalculated in LibreOffice. Excel has not been used.

**A shared formula's child is stated only when its master reads one way.** Only
the corners of references move. Where a token could be a cell or a sheet, a name,
a function or the intersection operator, or a reference would leave the sheet,
the child is not stated.

A formula the reader can't state, such as a data table's, such a child, a shared
formula with no master or an empty element, appears in the outline as
`CellContent::Unreadable`, and that cell can't be edited: there is nothing for a
guard to compare.

`fullCalcOnLoad` is not set, since the plan allows only the sheet parts to
change. Charts and pivot caches that cover a changed cell keep their stored
values and are listed in `stale_caches`.

If a formula cell stops being one and the calculation chain lists it, or a cell
becomes a formula and the chain doesn't list it, the chain is removed with its
relationship and content type, and Excel rebuilds it. An edit of a value leaves
it alone.

**What a missing `<v>` does.**

| Program | Behaviour | Status |
| --- | --- | --- |
| LibreOffice 26.8.2.2 | Computes the formula on load, even set never to recalculate | Seen: the budget reads 60 as loaded, while a copy that keeps the old `<v>` reads 50 |
| Excel | May compute on load, or show an empty or zero result until a recalculation, depending on `calcPr` and the calculation mode | **Not verified.** Check in Excel on Windows, in automatic and manual mode, without pressing F9 |

Excel's acceptance of an omitted calculation chain and of inline strings also
needs that check.

#### Results before a save

`Document::calculate` works out the formulas that have no stored result, or all
of them, for a client to show. **It writes nothing and never guesses.** An
outcome is a value, or a sentence saying why the result can't be told: a function
that isn't worked out, one that depends on the time or chance, an array formula,
formulas that refer to each other in a circle, a range where one value is needed,
or a place where programs differ. Such places are dates before March 1900, text
that is a number only in some countries' settings, the order of text with marks
in it, TRUE or FALSE compared with a number or text, looking up a near value in a
range that isn't sorted, and roundings that hang on a number's last bits.

It knows the operators and some 130 functions: arithmetic, sums, counts and
averages with and without conditions, `SUMPRODUCT` over arrays, choices, lookups,
text, dates and simple loans. Names, table columns and other sheets are followed.
Where a formula without a result needs others, those are worked out first,
however long the chain. `Limits::steps` bounds the work.

**Where Microsoft documents what Excel does and LibreOffice does something else,
the result is Excel's** and `Calculated::differs` names the rule. There are
four, each with its source in
[`calc/rules.rs`](documents/src/sheet/calc/rules.rs):

| In Excel | Example | LibreOffice |
| --- | --- | --- |
| TRUE and FALSE are words where text is expected | `TRUE&"a"` is `TRUEa` | `1a` |
| TRUE and FALSE in cells aren't numbers to `SUM`, `COUNT`, `ISNUMBER`, `SUMPRODUCT` and the like | `COUNT` passes over them | Counts them |
| Text that is a number counts in `SUM`, `MAX` and the like when given by itself | `SUM(1,"3")` is 4 | An error |
| `AND`, `OR` and `XOR` pass over text in an array | `AND({"x",TRUE})` is TRUE | An error |

Microsoft's pages don't say what `TRUE=1` or `1<TRUE` gives, so such a result
can't be told. Nor can `AVERAGE(3,TRUE)`: the function's own page says the TRUE
isn't counted, and the reference for developers says it is. Nor can `IF("1",…)`
and `NOT("TRUE")`, where text stands for TRUE or FALSE.

`oracle/values.py` has LibreOffice work out the same formulas, some 210 chosen
ones and 3,000 random ones, and compares: numbers to one part in 10^12. Of an
error only that there is one is compared, since LibreOffice has some of its own.
For a chosen formula under one of the four rules, what LibreOffice gives instead
is written down in `results.rs` and must be exactly what it shows. A random one
is left out and counted, and the run fails if those are more than one in twenty
of the results compared. Excel itself has not been used.

### Limits

| `Limits` | Default |
| --- | --- |
| Package | 100 MiB |
| Inflated, one part and all parts | 64 MiB, 256 MiB |
| XML depth and elements parsed | 256, 3,000,000 |
| Edits in a call | 10,000 |
| Formula references followed | 500,000 |
| Cells read and functions called in working out formulas | 20,000,000 |

Each `outline` or `apply` has these to itself. Of the accepted corpus files, the
heaviest call used 46% of the elements (1.4 million, a 28 MB workbook), 27% of
the part size, 7% of the total size and 5% of the references.

Inflation is capped on the bytes produced, and each part read is checked against
its declared size and CRC. Parts not read are copied without being inflated. A
DTD is refused, as is an element with over 1,024 attributes. Text copied into
cells from shared strings and shared formulas is capped at the total limit. Edits
times what each must pass over are bounded.

An edit is refused if the bytes between two entries hold a local file header:
it would be an entry the directory doesn't list, carried into the new file. No
corpus file is refused for it.

A digitally signed package is refused. So is one whose "Unicode path" extra field
renames an entry, since readers that follow it see another package; the log's
type check still accepts it.

### Independent checks

The scripts beside [`run.sh`](documents/oracle/run.sh) share no code with the editor.

- `compare.py` uses Python's standard library: raw entry bytes and attributes,
  the set of changed parts, and that only text, the target cell and stored
  results differ in the XML.
- `run.sh` reads the files with LibreOffice in the `gotenberg/gotenberg` image,
  pinned by digest, with no network, a read-only root, an unprivileged user and
  bounded memory, CPU, processes and time.
- For a workbook, `stored.py` takes each formula's stored result from the
  sheet's XML, since LibreOffice recalculates some formulas on load whatever it
  is told. After a hard recalculation, numbers are compared as numbers (to one
  part in 10^12) and text as text. A result kept through the edit that now
  differs is stale. One that already differed before the edit is not judged, and
  is counted. A case is excused only if LibreOffice fails on the
  unedited file in the same way, and each one is listed. Five control files keep
  a stale result: in a plain formula, an array formula, behind a number format,
  in the tenth digit and beside an empty value. The run fails if any is not
  reported, and a control is never excused. `selftest.py` tests these judgments
  without LibreOffice.
- `grammar.py` has LibreOffice read random formulas the editor accepts, valid
  ones and ones broken in one place that still pass. None may be a syntax error,
  and known broken controls must be. LibreOffice takes more than Excel does and
  closes a missing final bracket itself, so this bounds the checker on one side.

- `shared.py` compares each shared formula child as LibreOffice reads it with
  the same cell written out as the editor states it, over random masters full of
  two-sheet ranges, spans of sheets and names that look like cells.

The judgment is LibreOffice's evaluation, not Excel's. The image is a third
party's and is used only to test; nothing ships it.

To run them on the M0d edits:

```sh
export AULORA_DOCUMENTS_OUT=$(mktemp -d)
cargo test --locked -p aulora-documents --test oracle --test grammar --test shared -- --ignored
python3 -I documents/oracle/selftest.py
python3 -I documents/oracle/compare.py "$AULORA_DOCUMENTS_OUT"
documents/oracle/run.sh "$AULORA_DOCUMENTS_OUT" > /tmp/oracle.log
python3 -I documents/oracle/verdict.py /tmp/oracle.log "$AULORA_DOCUMENTS_OUT"
```

With the services running, `cargo test --workspace` adds the ten committed
revisions to the same directory.

### Editing a corpus

```sh
AULORA_DOCUMENTS_OUT=$(mktemp -d) AULORA_FILES_CORPUS=@/tmp/list \
  cargo test --release --locked -p aulora-documents --lib edit_the_corpus -- --ignored --nocapture
```

For each accepted Office file it checks that no edit returns the same bytes, sets
the first target that takes an edit, and runs `compare.py`. `run.sh` then takes
the same directory.

On the same 1,822 files, 596 Office files pass the type check: 163 Word, 91
PowerPoint and 342 Excel. No edit returned the same bytes for every one. 501
took an automatic edit and passed `compare.py`, and 55 had nothing to edit: no
text in any addressable paragraph. LibreOffice found the new text in every edited document and presentation it
could read, and no stale formula result. Of 18,630 stored results kept through
an edit, 1,050 aren't judged, since LibreOffice already computed something else
before it. Two documents aren't judged at all: LibreOffice fails on them
unedited too.

The other 40 were refused:

| Reason | Word | PowerPoint | Excel | What they are |
| --- | --- | --- | --- | --- |
| Digitally signed | 8 | 3 | 2 | Signed samples |
| Document protected | 8 | | | Protection enforced in settings |
| Tracked changes switched on | 5 | | | |
| Protected sheet, locked cell | | | 3 | Every editable cell is locked |
| Table header | | | 1 | The only cells are a table's headers |
| DTD | 1 | | 3 | Entity-expansion and external-entity attacks |
| Nesting too deep | 1 | | | 5,000 tables inside one another |
| Entry names read two ways | 1 | | | A Unicode path field renames the main part |
| Cells out of order | | | 2 | Cells addressed `A0` and `B` |
| Unreadable workbook | | | 1 | A pre-release Excel namespace |
| Damaged part | | | 1 | A fuzzer case with a bad checksum |

### Not covered

- Word, Excel and PowerPoint have not opened any output.
- Text boxes, headers, footers, notes, comments, slide notes, layouts, masters.
- Excel's data validation is not enforced, and ranges a protected sheet lets
  some users edit are treated as locked.
- Table calculated columns are not filled down into a cell that is set.
- Stale charts and pivot caches are reported, not refreshed.

### Editor invariants

| What the test shows | Test (`documents/tests`) |
| --- | --- |
| The budget edit changes `sheet1.xml` and `sheet2.xml` only, by exactly the value and the lost result of `Summary!B2` | `plan::the_budget_…` |
| Ten saves through the log: one new head each, no sibling, each committed download verified | `../tests/office.rs` |
| One paragraph changes only `word/document.xml`, one title only `slide1.xml`, found by presentation order | `plan::one_paragraph_…`, `…one_title_…` |
| Untouched entries keep bytes and attributes, with data descriptors, ZIP64, a comment and an unreferenced part | `package::untouched_entries_…` |
| No change returns the original bytes; signed packages are refused | `package::an_edit_that_changes_nothing_…`, `…signed_…` |
| Each limit applies; a part must match its size and CRC; a lying size does not raise the cap; doubtful XML is refused | `package::each_limit_…`, `…a_part_must_be_…`, `…a_bomb_…`, `…xml_that_could_…` |
| Where new text goes, blanks, and prefixes, declaration and byte order mark left alone | `word::new_text_…`, `…blanks_…`, `…prefixes_…` |
| Each thing a range may not cross, each protection, guard and address | `word::*`, `slides::*` |
| Each way of referring to a cell drops or keeps the result; unknowns drop; shared and array formulas | `depend::*` |
| Array formulas are dropped with what they fill and their readers; a spilled result goes with its array | `depend::array_results_go_together_…` |
| An array formula over unlisted array cells or over where a spill could reach is dropped, with its readers | `depend::readers_of_cells_an_array_…`, `stale::an_array_formula_also_reads_…` |
| A table reference narrows to an unambiguous column and otherwise takes the table | `stale::a_column_name_is_read_whole_…`, `…an_unambiguous_column_…`, `depend::names_and_tables_…` |
| A shared child is stated only when its master reads one way | `shared::*` |
| Alternatives around anything whose absence allows an edit refuse or lock it | `alternate::*` |
| A formula that can't be stated can't be edited; shared formulas are shifted whatever surrounds their references; `_xHHHH_` is distrusted | `stale::a_cell_whose_formula_…`, `…a_shared_formula_…`, `…a_formula_holding_…` |
| How cells and rows are written, each cell refusal, the calculation chain | `cells::*` |
| Which new formulas are written: functions, argument counts, array and text constants, reference-only parameters, every pair of neighbouring tokens | `formulas::*` |
| Random valid formulas are all accepted | `grammar::every_formula_built_…` |
| Random edits: only text or the target differs, dependents are exactly those a separate model finds, and the reverse edit restores the text or value | `property::*` |
| Truncated, bit-flipped and mutated input and random formulas end in bounded time without a panic | `hostile::*` |

## PDF highlights

[`aulora-pdf`](pdf/src/lib.rs) takes a PDF's bytes and returns them with
highlights added. It is safe Rust with `#![forbid(unsafe_code)]`, links no C
library and has no database, network, clock or async code.

```rust
let document = Document::open(&bytes, Limits::default())?;
let seen = Seen { page_count: document.pages().len(), pages: document.pages().to_vec() };
let applied = document.highlight(&seen, &[highlight])?; // bytes, added, replaced
```

**This is not an M0d pass.** Adobe Acrobat has not opened any of these files.

### Why not PDFium, or a PDF library

PDFium renders in the apps. The server doesn't write with it: a save parses a
file a stranger uploaded, and PDFium is C++
([decision][pdf-decision]). It is used here only as a judge, in a container.

`lopdf` 0.48 was tried against the same limits and not used. It reads
`/Rotate 90 /Rotate 0` as 0 without complaint; it inflated forty 100 MiB object
streams from a 4 MB file, since its cap is per stream with none on the total;
it loads every object up front and repairs a damaged cross-reference unless
told not to; and it writes an object out again from its parsed form, so a
rewritten page would not keep its bytes. The crate has a reader of its own for
exactly what is needed: the cross-reference in both forms and hybrids, object
streams, the page tree and the objects the checks read.

[pdf-decision]: ../../docs/rust-redesign/architecture.md#m0d-pdf-saves-23-december-2026

### What is written

The output is the file given, byte for byte, followed by an incremental update:

- for each highlight, an annotation and its appearance, a form that fills the
  quadrilaterals with a multiply blend so that text under it stays dark;
- each highlighted page, as it was written except for `/Annots`, which becomes a
  direct array of what it held and the new references. An array the page
  referred to is left alone, since other pages may refer to it;
- a cross-reference of the same kind as the file's last (a table after a table
  or a hybrid, a stream after a stream) with `/Prev`, and the last trailer's
  other entries with their values as written.

New objects take numbers above every number listed or referred to; free numbers
are not taken up again. `/ID` is not changed: the crate has no randomness. No
highlights give the file back as it is. All highlights are made or none, and
before returning, the result is opened again and compared: the prefix, the
place of every other object, the pages, every other entry of a rewritten page
and what each annotation says.

A highlight has a page, quadrilaterals in that page's default user space, a
colour, an opacity, an author, an optional note, and a date and name the caller
supplies. `/Rect` encloses the quadrilaterals. `Document::pages` gives each
page's media box, crop box, `/Rotate` and `/UserUnit`; the first three resolve
inheritance, and `/UserUnit` is a page's own.

**The order of `/QuadPoints`** is top left, top right, bottom left, bottom
right, as the text reads. The specification's figure goes counterclockwise,
and readers don't: PDFium names this order and takes its rectangle from the
second and third points
(`CPDF_Annot::RectFromQuadPointsArray`, `core/fpdfdoc/cpdf_annot.cpp`, read on
23 December 2026), and pdf.js says real files depart from the specification and
sorts the corners itself (`getQuadPoints`, `src/core/annotation.js` at
`2ad1aca857b3`). The oracle takes the appearance away and lets PDFium draw from
the points, and a planted counterclockwise file draws nothing.

### The guard

The caller passes what it saw: the page count and, for each page highlighted,
its object, boxes, rotation and user unit. Any difference is `the file has
changed since it was opened`.

### What is refused

The rule behind most of this: **where PDFium, which the apps render with, and
the specification would read a file differently, and the edit would change what
is shown, the file is refused.**

| Refused | Because |
| --- | --- |
| Encrypted | An `/Encrypt` entry in any trailer of the chain, null included. This includes files with only an owner password, which open without one |
| Signed | A `/ByteRange`, a `/Sig` or `/DocTimeStamp` dictionary, a signature field with a `/V` that isn't null (its `/FT` inherited or not) or such a `/Perms`. Null includes a reference to an object written as `null`, not one to a missing or empty object. Every listed object is read, so one hidden in an object stream or behind a repeated key counts. An empty signature field does not |
| XFA that draws the pages | An XFA form with `/NeedsRendering` or without fields |
| A damaged or doubtful cross-reference | `startxref` as part of a longer word, a name or a comment, or not followed by white space, digits and `%%EOF`; an offset that isn't the object it claims; a loop; two places for one object in a section; a hybrid whose stream places what its table calls free (qpdf takes it as deleted); an object numbered past a third of the file's length (qpdf skips it, and a longer file would bring it back). Nothing is searched for or rebuilt |
| A loose table that reads two ways | Where a table entry isn't 20 bytes, PDFium may rebuild by reading through the file. Such a file must be nothing but whole objects, tables, trailers and `startxref`, and reading through must find what the table says |
| References that could be read two ways | A reference of another generation than the object listed (PDFium ignores generations); a number with nothing at it that an older section filled (PDFium ignores a free entry of generation 0); an older section listing a higher generation (PDFium keeps it, and would never see the rewritten page) |
| An ambiguous page tree or page | A node visited twice, a `/Count` that isn't true, a repeated key or stray token in a node or page, a catalog, node or page not closed by `endobj`, a `/Parent` chain (which PDFium follows, stopping at a null) that shows a page with another box or rotation than `/Kids` does |
| A highlighted page that derails a reader | A stray token or a non-number such as `10nullR` anywhere in the page or in its annotations array, or an array not closed by `endobj` |
| No readable size | A missing or empty media box, a rotation that isn't a quarter turn |
| Other compression | Cross-reference and object streams may use Flate with PNG prediction only. One that ends at a sync flush without being closed is read |

Elsewhere, what readers pass over is passed over: a stray token in a font
descriptor, or a catalog that repeats `/PageMode`. For a page holding a stray
that isn't highlighted, `Document::pages` can give a box or rotation that PDFium
doesn't show; such a page can't be highlighted.

A highlight is refused if its author or note holds a control character other
than a tab or line break (U+001B starts a language code in a PDF text string,
and PDFium cuts the note there), or if its name is already on the page, however
that name is written, a language code aside.

**Colour and opacity.** White paper takes the colour
`1 - opacity × (1 - channel)`. It must darken by 0.1 in some channel, or the
highlight can't be seen, and keep a relative luminance of 0.175, or black text
loses a contrast of 4.5 to 1. So white and near-nothing opacity are refused, as
are black and pure blue at full opacity; yellow, green and red at full opacity
pass. Each highlight is judged alone: two over each other multiply twice.

### PDF limits

| `Limits` | Default |
| --- | --- |
| File | 100 MiB |
| Inflated, one stream and all | 32 MiB, 64 MiB |
| Nesting, values in one object | 100, 500,000 |
| Objects, pages, page tree depth | 1,000,000, 200,000, 256 |
| Cross-reference sections | 1,024 |
| Highlights, quadrilaterals in a call | 10,000, 100,000 |
| Appended by a call, the copied trailer included | 64 MiB |

The object limit also bounds the entries of object stream headers, per stream
and in all, and the kids and fields waiting to be read; four times it bounds the
cross-reference's records and subsections. Each `open` and `highlight` counts
the bytes it parses, to twice the file and the inflation limit, so that
overlapping objects can't be read over and over.

**Memory.** A call holds its output, what it inflated (twice, while the result
is read again), the cross-reference (twice) and a few parsed objects.
`memory::what_a_call_holds_…` builds the worst file it can against each limit
and counts allocations in a release build: the most was 360 MiB beyond
the file given, for one that combines them, and the test fails past 512 MiB.
Adding every bound together is an estimate of under 1 GiB, which no file built
came near. The corpus's largest file, 8 MB, held 8 MiB. A server should still
bound how many calls run at once.

In a release build on the development machine, 10,000 highlights in one call
took 0.22 s, a file of 100,000 pages was opened and highlighted in 0.4 s, and
the slowest corpus file took under 50 ms.

### PDF checks

The scripts in [`pdf/oracle/`](pdf/oracle/run.sh) share no code with the editor.
`run.sh` builds an image of two readers, each fetched from its publisher and
held to a SHA-256 ([`Dockerfile`](pdf/oracle/Dockerfile)): PDFium through the
`pypdfium2` 5.16.0 wheel, and qpdf 12.4.4's Linux build. It runs them with no
network, a read-only root, an unprivileged user and bounded memory, CPU,
processes and time.

- **PDFium** compares before and after: page count, each page's box, rotation
  and text, the earlier annotations, and the new ones' quadrilaterals,
  rectangle, name, author and note. On the highlighted pages every pixel
  outside the highlight is identical, at least nine in ten of the lit pixels
  well inside change and none gets lighter, black text on white under one
  highlight stays readable, and a colour that couldn't show fails. With the
  appearances removed,
  upright highlights drawn by PDFium from `/QuadPoints` land in the same place
  (it draws no turned ones). Each picture is rendered in a fork that has drawn
  nothing, because PDFium's caches make a render depend on what came before.
- **qpdf** must read the cross-reference with recovery switched off and no new
  complaint. It compares every object: only highlighted pages are written anew,
  by its cross-reference and its own reading, and the additions are the
  highlights' and the cross-reference's.

A file is excused from PDFium only if PDFium crashes or hangs on the unedited
file in the same way, and from either reader never for a fault of the script.
`selftest.py` plants faults the readers must report and checks which failures
excuse a file.

Besides the synthetic pages, the cases hold documents bent where readers
differ (`tests/fixtures/random.rs`): each is refused or must pass both.

```sh
export AULORA_PDF_OUT=$(mktemp -d)
cargo test --locked -p aulora-pdf
cargo test --locked -p aulora-pdf --test oracle -- --ignored
pdf/oracle/run.sh "$(mktemp -d)" 600 selftest.py
pdf/oracle/run.sh "$AULORA_PDF_OUT" > /tmp/pdf.log
python3 -I pdf/oracle/judge.py /tmp/pdf.log "$AULORA_PDF_OUT"
```

With the services running, `cargo test --workspace` adds the smoke case: one
highlight saved through the log, one new head and no sibling, the committed
bytes downloaded, and the source revision's digest unchanged.

### On a corpus

```sh
AULORA_PDF_OUT=$(mktemp -d) AULORA_FILES_CORPUS=@/tmp/list \
  cargo test --release --locked -p aulora-pdf --test corpus -- --ignored --nocapture
```

On the 1,134 PDFs of the [corpus above](#trying-it-on-a-corpus): every accepted
file is returned unchanged by no edit, and 1,047 took a highlight on their
middle page. PDFium and qpdf reported no fault in any.

| Refused | Files | What they are |
| --- | --- | --- |
| Damaged or doubtful cross-reference | 41 | No `startxref`, offsets pointing elsewhere, objects numbered past a third of the file. qpdf, with recovery off, calls 40 damaged or warns; in the other an object stream holds another object than the cross-reference names |
| Encrypted | 23 | Each names `/Encrypt` |
| Digitally signed | 7 | Each holds a `/ByteRange` |
| Page tree | 5 | A loop, counts that are wrong or missing, a stray token in a page |
| XFA | 4 | `/NeedsRendering true` |
| Damaged stream | 2 | A `/Length` that doesn't reach `endstream` |
| Compression | 2 | Brotli, and a fuzzed filter |
| Not a PDF | 2 | No header at byte 0, which the type check also refuses |
| No readable size | 1 | A box without area |

Not hidden in that result:

- PDFium judged three files not at all, and qpdf alone passed them:
  `tiling-pattern-tiny-steps.pdf` and `-large.pdf` don't finish rendering
  unedited, and `jpx_numcomps.pdf` crashes it unedited.
- On 23 pages nothing under the highlight could change, being black.
- qpdf already complains of 69 unedited files, mostly of linearization hints,
  also of table lines a byte too long, white space before `xref` and a
  cross-reference stream that doesn't list itself. It says nothing new after.

### Not covered by the PDF editor

- Adobe Acrobat, Preview and browser viewers have not opened any output, and
  printing was not checked. pdf.js was read, not run.
- Removing or changing an annotation. Text, ink, comments and annotated copies
  have [a page of their own](pdf/README.md).
- A highlight is not entered in a tagged file's structure tree, and has no
  popup.
- Turned quadrilaterals are checked in the appearance, not as PDFium would draw
  them from the points.
- A cross-reference wrong only where no listed object stands, for instance in a
  free list, is not looked for.
- The readers' differences above are those found by reading PDFium's source and
  by review and random damage. pdf.js, MuPDF and Acrobat may differ elsewhere.

### PDF invariants

| What the test shows | Test (`pdf/tests`) |
| --- | --- |
| Appended in the file's own form, the original as prefix, pages unchanged; no highlights return the input | `edit::a_highlight_is_appended_…`, `…no_highlights_…` |
| A rewritten page keeps every key byte for byte; existing annotations keep order and bytes; a shared array gains nothing elsewhere | `edit::a_rewritten_page_…`, `…existing_annotations_…`, `…a_shared_array_…` |
| Generations, `/Prev` chains, a missing final newline, free and dangling numbers, trailer entries, flushed streams | `edit::*` |
| Text outside ASCII; quadrilaterals all drawn the same way round | `edit::text_outside_ascii_…`, `…every_quadrilateral_…` |
| Pages with inheritance resolved; each difference from what was seen; each bad quadrilateral, colour, date, name and length | `guard::*` |
| Encryption however written and wherever in the chain; signatures wherever they stand; XFA; each doubtful cross-reference, page tree, size, object and compression | `refuse::*` |
| Each limit; a bomb; overlapping objects; a shared array copied to many pages; 10,000 highlights; 100,000 pages | `limits::*` |
| Truncated, flipped, mutated and cyclic input and deep nesting end without a panic | `hostile::*` |
| Random documents, three edits each: pages kept, only highlighted pages rewritten, every highlight kept | `property::*` |
| Each way PDFium and the specification differ above; text, names, colours, nulls and the copied trailer | `readers::*` |
| A long object stream header is refused; the worst file for each limit stays under 512 MiB | `memory::*` |
| Documents bent where readers differ are refused or edited soundly | `property::bent_documents_…` |
| A result with one thing wrong is refused by the check | `../src/verify_tests.rs` |

## Encryption

XChaCha20-Poly1305 over segments of 1 MB (`AUF2`). A segment's nonce is 19 random
bytes of the object, the segment's number and whether it is the last. The associated
data binds the key, file ID, plaintext digest and key version. `KeyProvider` supplies
the current version and old ones for reading. Objects are not re-encrypted on
rotation. Errors carry no keys, plaintext or signed URLs, and nothing is logged.

`parts` gives a segment out before the rest was read, so it can't compare the digest of
the whole file. It doesn't have to: the digest was compared when the object was stored,
and each segment opens only with that digest, in its own place. A download that fails
on the way ends early and never with other bytes. `bytes` compares the digest as well.

Objects in one piece (`AUF1`) are from before that and were in no release. They aren't
read any more: a file that a test server stored before 28 December 2026 counts as altered.

## In the server

[`rust/backend/src/files`](../backend/src/files/README.md) has the migrations, routes,
events, keys, settings and jobs that this needs. Sessions, access and revocation are its
[`Host`](src/host.rs). Still owed:

- **Restore.** The installer has to call `mark_restored` and `accept_losses`. The server
  has [an entry](../backend/src/files/README.md#after-a-restore) for that.
- **Backups.** The server's backup holds a lock that its deletions share, so
  `begin_backup` and `finish_backup` aren't called.
- **Wake-ups.** The log keeps a Postgres listener of its own, for `subscribe`, which the
  server doesn't use.
- **Alerts.** The rows of `file_jobs` aren't delivered. A stale save is announced on the
  file's stream.
- **Load.** Hashing and sealing run on the async threads, for at most four files at once.
- **Workspace.** `rust/files` keeps its own lockfile and workflow. What the server uses of
  it is in `rust/Cargo.lock` and `rust/licenses/inventory.toml` too. `cargo deny` checks
  the licenses of the rest, and nothing checks its inventory: `cargo xtask license-drift`
  would call an entry for a crate that only this workspace uses stale. The three
  `fuzz/Cargo.lock` files are for testing only and neither check covers them.
- **Edits.** The server runs the document engines in
  [a process of their own](../backend/src/files/engines/README.md) for each request. An
  app has to show refusals, results that can't be told and charts that are stale, and
  place highlights from the pages that `aulora-pdf` reports.

## Limits of these slices

- An edit holds the package, its parsed parts and the outline in memory: several
  times the inflated size, more than a server should run many of at once.
- Whole objects are held in memory to check, encrypt, verify and stream (100 MiB
  by default, about three copies at peak).
- The 14-day epoch cap is the host's to enforce, and the server does. Session expiry in
  `standalone` uses the database clock; every rule this crate owns uses the injected one.
- A stale save off a base whose bytes already expired is still kept as a
  sibling; that base cannot be downloaded for comparison.
- A delete request that times out may still be applied by the store later. Only
  objects no backup references are ever claimed.
- `S3` bounds its requests; another `ObjectStore` must bound its own.
- Receipts are never deleted.
- A member can stage uploads that are later refused (a create over a taken ID).
  They expire with their lease; there is no per-member quota.
