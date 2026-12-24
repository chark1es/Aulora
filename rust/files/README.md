# File revision log · M0d slice 1

The server's authoritative log for Office files and PDFs: concurrent saves,
immutable encrypted objects, collection and restore. The specification is
[Authoritative Office and PDF revisions][plan]. It is a library with no HTTP
layer and no UI.

The owner authorised starting this server work before Checkpoint B
([decision of 23 December 2026][decision]). Checkpoint B stays open and nothing
here counts as an M0d pass.

This crate is a workspace of its own with its own lockfile, because `rust/`'s
manifest, lockfile, server and crates are inputs to a recorded latency series.
The M0d slices join the server once, at the end.

[plan]: ../../docs/rust-redesign/architecture.md#authoritative-office-and-pdf-revisions
[decision]: ../../docs/rust-redesign/architecture.md

## Run

The tests need Postgres 17.11 with a role that may create databases, and MinIO
or another S3-compatible store. Without them every test fails; none skips. Use
disposable containers: each test creates a database and a bucket, and a failed
test leaves both behind.

```sh
export AULORA_FILES_DATABASE_URL=postgres://postgres:fixture@127.0.0.1:55433/postgres
export AULORA_FILES_S3_ENDPOINT=http://127.0.0.1:59000
export AULORA_FILES_S3_KEY_ID=fixture AULORA_FILES_S3_SECRET=fixture-secret
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo deny --config ../deny.toml check licenses
```

[The workflow](../../.github/workflows/rust-files.yml) has the pinned images and
`docker run` lines.

## Schema

[The migration](migrations/0001_files.sql) applies on top of the server's.
Times are milliseconds from an injected clock.

| Table | Holds |
| --- | --- |
| `files`, `file_grants` | A file's workspace, name and format; who reads and who edits |
| `objects` | Every key ever staged, with its owner, save ID, digest, lease and state. Never deleted |
| `revisions`, `revision_parents` | Immutable history. A trigger refuses updates and deletes |
| `object_refs` | The revisions whose bytes are retained |
| `file_heads` | One head per file; the row every commit on that file locks |
| `conflicts` | A stale-save branch: fork point, tip, and the resolution that closed it |
| `save_receipts` | `UNIQUE (file_id, save_id)`, payload digest, stored result |
| `file_streams`, `file_events` | Per-file sequence and events |
| `file_jobs` | Stale-editor alerts |
| `expiries`, `holds` | Retention log; protection hooks |
| `gate`, `backups` | Restore switch; backups in progress |

Invariants, and the test that proves each:

| Invariant | Test |
| --- | --- |
| The head advances only from the opened base; a stale save is a sibling off it with one alert | `races::ten_forced_races_keep_both_versions` |
| A resolution is guarded by both tips and has both parents; no sibling is promoted | `races::resolution_is_guarded_by_both_tips` |
| "Keep both" forks to a new file with only the confirmed access | `races::keep_both_forks_the_other_version`, `…refuses_a_taken_file…` |
| Saves and resolutions serialize per file | `races::a_save_and_a_resolution_serialize_per_file` |
| One save ID, one payload, one result, and no second upload | `receipts::*` |
| A death before or after commit leaves all or nothing | `crash::death_before_commit`, `…after_commit…` |
| History never changes | `receipts::history_is_immutable` |
| Only a live, unclaimed, verified stage of this save publishes; a claimed key never does | `storage::*`, `crash::death_after_claim` |
| Interrupted and failed deletes, and late uploads, are cleaned up | `storage::a_failed_delete…`, `…late_upload…`, `crash::death_during_deletion` |
| Heads, unresolved branches, their bases and holds keep their bytes | `retention::an_unresolved_branch…`, `…holds_protect…` |
| Retention under 30 days is refused | `retention::short_retention_is_refused` |
| Deletion waits out backup retention and active backups | `retention::nothing_is_deleted_during_a_backup`, `…starts_after_a_claim…` |
| A restore opens only when every referenced key and digest verifies | `restore::*` |
| Unauthorized callers change nothing and learn nothing | `authorization::*` |
| Each reader gets each event once; a revoked reader stops | `streams::*` |
| An object opens only under its own key, file and digest | `crypto::tests::*`, `restore::a_missing_key_or_altered_object_is_refused` |
| The content matches the declared type, within bounds | `input::*` |

## Lock order

Every commit runs at `SERIALIZABLE` and retries serialization failures and
deadlocks up to ten times with jitter and the same IDs.

1. The receipt: `(file_id, save_id)`.
2. The gate, shared.
3. Policy and resource rows: `sessions`, `members`, `files` (inserted here for a
   new file), `file_grants`.
4. `file_heads`, by file ID. `conflicts` rows are only touched under it.
5. Link rows, by ID. None exist yet.
6. `objects` rows, by ascending key.
7. `file_streams`, by ascending `(workspace, stream_id)`.

The rows a command needs are known from its input, so the set never expands.
Rows that nobody else can see yet (a new file's head, its revisions) are
inserted where convenient. Expiry and holds take the gate, the head, then
objects. Collection takes the gate, an advisory lock it shares with
`begin_backup`, then objects with `SKIP LOCKED`; it runs at `READ COMMITTED` so
that its recheck sees the latest rows.

## Stages and claims

```text
          upload verified        publish (commit)
 staged ─────────────────▶ verified ───────────────▶ live ──┐ last ref expired,
   │                          │                             │ then backup period
   └──── lease expired ───────┴──────▶ claimed ◀────────────┘
                                          │ store delete succeeded
                                          ▼
                                       deleted   (tombstone, swept for late uploads)
```

- A stage row commits before its upload, under a fresh random key.
- Upload reads the object back, decrypts it and checks length and digest before
  marking it verified.
- A lease is live while `now < lease_until`. Only a live lease renews. An expired
  one is retried under a new key.
- Publishing and claiming both lock the row. A commit that holds it wins,
  because collection skips locked rows. A claim that committed first wins,
  because a claimed row is never publishable again.
- A claim is durable: deletion happens after commit and is retried until it
  succeeds. `collect` claims at most 100 objects a call.

## Retention, backup and restore

Nothing expires unless the policy sets a retention of at least 30 days. A
revision's 30 days count from when its first child appeared (from its own
creation if it has none), so a long-lived head is not expired the moment it
moves. A revision on an unresolved branch, that branch's base, a head and a held
revision never expire. Expiry deletes the reference and logs it; the revision
row stays.

`hold` and `release` are the protection hooks for open sync gaps, common bases
and pending deliveries. Nothing calls them yet.

A backup is `begin_backup`, the Postgres snapshot, the bucket copy, then
`finish_backup`. While any backup is unfinished nothing is claimed or deleted.
Encryption keys are backed up separately.

To restore, run `verify_restore` on the restored database and bucket **before
any server connects**. It closes the gate, verifies every referenced object,
adopts unknown objects as expired stages, ends the snapshot's stages and
backups, and reopens the gate. On a missing or altered object the gate stays
closed: writes, sync hooks, expiry and collection return `Closed`. Nothing
detects a restored database by itself; the restore procedure has to call this.

## Encryption

XChaCha20-Poly1305 with a random nonce per object. The associated data binds
the key, file ID, plaintext digest and key version. `KeyProvider` supplies the
current version and old ones for reading. Objects are not re-encrypted on
rotation. Errors carry no keys, plaintext or signed URLs, and nothing is logged.

## What integration needs

- **Migration.** `0001_files.sql` becomes the server's next migration; drop
  `aulora_files::migrate`.
- **Sessions.** `Actor` duplicates the session check because `Session` hides its
  token hash and `Session::allowed` requires the design channel. The server needs
  a channel-independent check that locks `sessions` then `members`.
- **Revocation and delivery.** `revoke_access` has no file scope, and delivery
  leases reference channels. File grant revocation and every byte chunk and event
  written to a socket need the same lease fence as messages. Today a revocation
  can commit between the access check and the caller's write.
- **Wake-ups.** Share one Postgres listener with the server.
- **Routes and protocol.** Authenticated routes for create, stage and save
  upload, resolve, head, revision, history, conflicts, bytes and alerts; event
  subscription over the sync socket, with message types in `aulora-protocol`;
  request body limits.
- **Configuration.** S3 endpoint, bucket and credentials; a `KeyProvider` over
  operator-held keys; retention, backup retention, lease and size limits.
- **Workers.** Scheduled `expire`, `collect` and `sweep`; delivery of
  `file_jobs`; an alert for a backup left unfinished.
- **Operations.** `begin_backup`/`finish_backup` around backups and
  `verify_restore` in the restore procedure.
- **Workspace.** Merge the lockfile, extend `rust/licenses/inventory.toml`, and
  fold this crate's CI into the Rust workflow.
- **Load.** Move hashing, encryption and the type check to blocking threads.
- **Later slices.** Link rows take position 5 in the lock order. Imports add the
  `(link_id, drive_file_id, remote_revision_id)` deduplication.

## Limits of this slice

- Whole objects are held in memory to encrypt, verify and stream (100 MiB by
  default, about three copies at peak).
- The retry epoch is the session expiry, as in the server. Nothing here caps a
  renewed session at 14 days. Session expiry uses the database clock; every rule
  this crate owns uses the injected one.
- A stale save off a base whose bytes already expired is still kept as a
  sibling; that base cannot be downloaded for comparison.
- Receipts are never deleted.
- A member can stage uploads that are later refused (a create over a taken ID).
  They expire with their lease; there is no per-member quota.
- The type check reads the ZIP directory and `[Content_Types].xml` only. It is
  not a safety check of the content.
