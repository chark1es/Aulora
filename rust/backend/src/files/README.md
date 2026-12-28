# Files with a history

Word, Excel, PowerPoint, PDF, pictures and text with every version they ever had, and the same files
in Google Drive. The history is [`rust/files`](../../../files/README.md) and the sync
[`rust/files/sync`](../../../files/sync/README.md). This module mounts both. The wire types and every
address are in [`aulora_api::files`](../../../crates/api/src/files.rs).

| File | What is in it |
| --- | --- |
| [`host.rs`](host.rs) | What the log asks the server: sessions, access, names, events |
| [`rights.rs`](rights.rs) | Who may do what with a file |
| [`act.rs`](act.rs) | Create, save, edit, restore, resolve, and downloads |
| [`change.rs`](change.rs) | Rename, move, share, delete and bring back |
| [`list.rs`](list.rs), [`stream.rs`](stream.rs) | Queries and live news |
| [`drive.rs`](drive.rs), [`grants.rs`](grants.rs) | Google Drive, and the connection to it |
| [`keep.rs`](keep.rs) | Retention, purging and deleted accounts |

## Who may use a file

- The **owner** does everything.
- **People it is shared with** read it, or read and edit it, wherever it is.
- In a **channel**, whoever sees the channel reads it, whoever may send files there edits it, and
  whoever manages messages there may also rename, move, share and delete it.

Everybody has to be a member of the workspace. A timeout leaves reading. An archived channel takes no
changes from it. A server's owner has no way into a private file.

## Saving

Content comes as an upload of [`attachments`](../attachments/README.md) for `Place::Own`. A `POST` then
turns it into a version. These are routes and not commands, because they talk to the bucket, which no
command may do while it holds its locks. The log applies each at most once for its `save` ID, for as
long as the file exists. A save over an old version waits beside the file as a conflict until
somebody decides.

The log commits at `SERIALIZABLE`, whose snapshot is older than any wait for a lock. So every change of
roles, members and channels moves the one row of `file_policy` on, by triggers, and every change of a
file's own readers moves `file_details.generation` on. A save that was allowed before then starts
again and is checked again.

At most four changes and sixteen downloads hold a whole file in memory at once. Others wait up to 30
seconds. A file has at most 100 MB, or less if the upload limit is lower. A download checks access
again after every MiB.

## Seams for other packages

**Document engines** ([`documents`](../../../files/documents/README.md), [`pdf`](../../../files/pdf/README.md)
and [`plain`](../../../files/plain/README.md)) are not connected yet. They implement [`Editor`](edit.rs) and connect with `use_editors`. An editor gets bytes and edits and gives bytes. It
does no I/O, and the same input has to give the same output, because a repeated edit is recognized
by its content. Without an editor a file opens for viewing. Text needs none.

**Connections** implement [`Grants`](grants.rs) and connect with `use_grants`: `owns` says whether a
connection to Drive is the caller's own, and `token` gives an access token, which is their
`seams::drive_token`. The engine's grant refers to the connection's ID. Without this nothing can be
linked, and everything else works. Their seams are filled in with

| Theirs | Here |
| --- | --- |
| `drive_picked` | `files::picked(ctx, user, connection, files)`. Links that had stopped go on in a job. New files wait for `Link`. |
| `drive_disconnecting` | `files::disconnecting(ctx, user, reviewed)`. The client gets the links to show from `files.driveAffected`. |
| `drive_ended` | Nothing. This module's own `Cleanup` does it. |

The same Google account under a new connection goes on with its old grant, so its files can too, each
once it has been picked again.

**Notifications** find what the sync has to tell somebody in `file_notices`, and hear of it as
`file_notice` on `user:<id>`. A notice names versions and reasons, never content.

**Operations.** `stored_objects_files` lists the objects that a backup needs. On a restored copy that is
held, the Drive jobs must not run: the adapter doesn't use `state.outbound()`, so a client that reaches
nobody doesn't stop it. Once the installer is merged, `turn` and `sync` in `drive.rs` have to ask
`state.held()` first.

## After a restore

Restore calls two functions of the log, on the new database and before a server uses it:

1. `Files::mark_restored`, as soon as the tables are filled and before the first process that writes
   connects. It closes the log's gate: nothing can be saved or collected, and nothing goes to Drive.
2. `Files::verify_restore`, once the bucket's objects are back and the server's key opens
   `file_keys`. It reads every object that a version needs and compares it. Then, in one transaction,
   it ends the uploads and backups that the snapshot had in flight, and opens the gate again.

If an object is missing or altered, or the process ends half way, the gate stays closed and
`verify_restore` can run again. `mark_restored` is the operator's word that this is a restored
database, so never call either on a live one. Both need the log as `log(state)` opens it. A backup
needs nothing of this: the lock `aulora.backup` already keeps every deletion away.

**One thing to settle with the installer.** Both databases use one bucket, and the installer keeps the
old database for going back. Step 2 takes objects that the restored database doesn't know for
leftovers, and the next `files.keep` deletes them without waiting. Files saved after the backup would
then be missing from the old database. So `files.keep` must not run until the operator gives the old
database up. Nothing calls the two functions yet.

## Google Drive

Before a file is linked, a client shows the text of `files.driveTerms` in full: what is pinned in Drive
for good, what can't be detected, and that a conflicted copy can stay visible for up to 90 minutes to
somebody who lost access. The link carries the ID of that text, and an old one is refused.

The engine's jobs run in the server's queue: `files.drive` once a minute, and `files.drive.now` after a
save or a decision. The engine has claims and a journal of its own, so two turns at once do no harm.

A file in a channel can only be linked, and its readers only be approved, by somebody who manages the
workspace: everybody in the channel then writes to that Drive file in the name of the account's holder.
When a file's readers change, the link stops until somebody approves the new ones.

The adapter has HTTP connections of its own. An upload to Drive must never be sent twice by any layer,
and the server's shared client can't promise that.

`AULORA_DRIVE_ENDPOINT` names a stand-in for Google in tests. It works only for `http://127.0.0.1:`.

## What goes away

- `FILE_RETENTION_DAYS` removes the content of versions that were replaced longer ago than that, at
  least 30 days. Without it every version stays. The history always keeps its entries.
- A deleted file can be brought back for 30 days. Then its content and its name go.
- Bytes stay for `BACKUP_RETENTION` days and one more, and are deleted only while no backup runs.
- With an account go its private files. One that others may edit becomes the first one's among them.
  What is in a channel stays.

## Decisions

- **The engine's tables are the server's**, in migrations 1300 and 1301, with the prefixes `file_` and
  `drive_`. Access is checked, the version written and the event sent in one transaction, foreign keys
  hold between them, and the serving role, backups and the installer need no special case.
- **Digests are keyed.** Nobody can confirm from a copy of the database that a file is a certain known
  document. The key is version 0 in `file_keys`, sealed by the server's own key. It never changes,
  because repeated saves are recognized by it. Visible are only a file's length, whether two versions
  are alike, and the digest of each sealed object, which backups need.
- **Names are sealed**, with the file's ID.
- **Locks.** The save's receipt, the log's gate, the policy, the file's row, heads by ID, objects by
  key, then streams by name.
