# Moving from 1.x to 2.0

`aulora import` copies the [final 1.x export](bridge-export.md) into an empty 2.0 database, once.
The code is in [`rust/backend/src/import`](../../rust/backend/src/import/mod.rs).

Until the last 1.x release is known (`RELEASE` in that folder), only rehearsals can finish. Every feature that 2.0
keeps has [its importer](#who-imports-what).

## Procedure

[Moving your server](../moving-to-2.md) leads through all of it. **The old server stays the real one until
traffic goes to the new one.** Everything before that can be thrown away.

### Settings that have to come along

`auloractl import --old-env <the old .env>` lists by name what is missing or different, and takes over what
you allow.

| Variable | Why |
| --- | --- |
| `AULORA_ENCRYPTION_KEY`, or `INSTANCE_SECRET` if there was no key | Opens the content. With a key manager, copy its variables instead |
| `AULORA_ENCRYPTION_KEY_VERSION` | Must be the version that the old server used. Change the key later |
| `AULORA_RETIRED_KEYS` | Older versions from a key manager |
| `BETTER_AUTH_SECRET` | Opens the second factors. Remove it after the move |
| `GITHUB_*`, `GOOGLE_*`, `MICROSOFT_*`, `APPLE_*`, `OIDC_*`, `AUTH_*` | People sign in as before. `OIDC_ISSUER` must be exactly the same |
| `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY`, `VAPID_SUBJECT` | Browsers know the server by that key. With another one everyone's browser notifications end. Verification fails if there is none here. The export doesn't say which it was, so compare it with the old `.env` |
| `SUMMARY_ALLOWED_HOSTS` | `host:port` of a model in your own network that writes summaries. The report says if it is missing |
| `PUSH_RELAY_URL`, `PUSH_RELAY_TOKEN`, `AULORA_SERVER_ID` | Wake phones. The switch and address in the old settings don't move |
| `UNIFIEDPUSH_ALLOWED_HOSTS`, `UNIFIEDPUSH_ENABLED` | The list that the relay had, for push servers at home. The second one only if it was off |
| `S3_*` | Where the new server keeps files. The bucket must exist. It needs room for all stored files, and may hold other things |
| `SEND_RATE_LIMIT`, `SEND_RATE_WINDOW_MS`, `UPLOAD_*`, `BACKUP_HOUR_UTC`, `BACKUP_RETENTION` | Limits and habits that people notice. Without them this server has its own, such as 30 messages in 10 seconds |
| `AUDIT_LOG_RETENTION_DAYS` | Set `180` if the old server didn't set it. Without it, the log is kept until an owner decides |

### If something goes wrong

Don't start the server yourself before the import is verified, for example with `docker compose up`. A server that
starts on the empty database makes it unusable for the import.

Without `auloractl`, run `aulora import` with a database that no server has started on and with the
[two database roles](../../rust/crates/crypto/README.md#database-roles) as for the server.

**If it stops,** run the same command again. It continues after the last committed batch, or with the
file that it was copying. Messages go on with the next channel. Each start checks the whole export again
before it goes on, which can take minutes.

**It isn't stuck** as long as it prints. It says how many messages are connected. Each channel is one piece
of work, and during a large one it prints every ten seconds how many of its messages are written. That
number starts after they are sorted, and at 100% they are still checked and their mentions stored.

**A long history** is first read and stored, and then connected: each message gets its place, its thread and
its quote. Verification reads all of it again and compares it. One machine of GitHub's with 4 processors and
16 GB of memory needed this for sealed messages, half of them in one channel:

| | 1,000,000 messages | 5,000,000 messages |
| --- | --- | --- |
| Checking the export | 4 seconds | 13 seconds |
| Reading and storing | 45 seconds | 4.3 minutes |
| Connecting | 63 seconds | 7 minutes |
| Verification | 72 seconds | 6.5 minutes |
| **Together** | **3 minutes** | **18 minutes** |
| Most disk at one moment | 3.1 GB | 10.8 GB |
| Memory of the import | 30 MiB | 45 MiB |

Postgres took 244 MiB of memory of its own at most.

**Don't reckon with a straight line beyond that.** With 5,000,000 messages, connecting took a third longer for
each one than with 1,000,000, reading 15% and verification 9%. Nobody has measured more yet. A slower disk takes
longer too, and reactions, files and everything else come on top. Your own rehearsal tells it best. The workflow
[Rust import scale](../../.github/workflows/rust-import-scale.yml) measures the messages.

**Leave room on the disk of Postgres:** 3 GB for each million messages, and 2 GB for its log. That is half as
much again as 5,000,000 messages needed. While they are connected, the disk holds them twice, and up to 3 GB of
temporary files. A full disk stops the import. Make room, and run the same command again. **If you archive the
log of Postgres,** the archive grows far more: by 42 GB for these 5,000,000 messages.

**How long it takes** depends on the stored files. The import reads each of them four times and writes
it once, and verification reads the export and the bucket again. Every five seconds it prints how many
bytes are done, how many there are and the speed, when the current file is done. A file is never held in
memory as a whole, however large it is. The workflow
[Rust import](../../.github/workflows/rust-import.yml) measures speed and memory with 2 GiB of synthetic
files, and a storage on the same disk.

**To go back before traffic goes to the new server,** stop the new server, drop its database and
[unfreeze the old one](bridge-export.md#operator-procedure). What was written on the new server while
you tested it is lost. **After that** the old server misses everything that people have written
since. Freeze the new one and repair it instead.

### What stops an import

Nothing is written until all of this is right, and every problem is listed at once:

- the digest, the format, the release and its revision
- every upgrade step of the old server, and the freeze
- the archive, each table and each stored file against the manifest
- every key version, by opening real content with it, and `BETTER_AUTH_SECRET` with a second factor
- an owner for each table, and an importer for each part of it
- the file storage, if the export has stored files
- an empty database, or one with an unfinished import of the same export
- no `AULORA_OPEN_REHEARSAL=1` without `--rehearsal`.

The server refuses to start on an import that is unfinished or unverified. Once it has started, the
import can't run or be verified again.

### The report

| Part | Meaning |
| --- | --- |
| The table | Every row of 1.x is in one column, so each line adds up. "Nothing to do" means that this part needs nothing from the row. Most of those are stored by another part, on a line of its own |
| Rejected rows | Damage. Verification fails until you add `--accept-rejected <number>` with their exact number |
| Leftovers | Rows that nobody misses, each with its reason, such as a password whose account is gone |
| References to something that is gone | The row is there without the part that named it |
| People for whom something changes as announced | [Changes from 1.x](changes-from-1x.md#import) explains each |
| People for whom something changes, and shouldn't | Always stops the move |
| Differences | The database isn't what the export says. Always stops the move. After 1,000 in one table the rest of it isn't compared |

It holds IDs and reasons, the email addresses of people for whom something changes, and the names of bots
that ran on the old server. **Those stand still:** run them elsewhere, or deploy them if the server has a
bot runner. It never holds content, secrets or their digests.

If a row must be repaired, unfreeze the old server, repair it there, and export again into a new
database.

### Rehearsals

`--rehearsal` accepts any 1.x build and goes on without the missing importers. All other checks stay.
Such a database never becomes a real server. To look at it, start the server with
`AULORA_OPEN_REHEARSAL=1`. It then runs no jobs and is held like a restored copy, so it sends no mail and
reaches no other service. Its backups stay on its machine. The same holds while it is verified.

**If somebody forgets `--rehearsal`,** the database is a real one. With `AULORA_OPEN_REHEARSAL=1` no server
opens it, because that would write to everybody.

## How it works

- **One outcome for each row.** Each batch commits up to 500 rows together with its checkpoint and with
  what became of each row, in `import_rows`. Verification fails if one is missing.
- **IDs stay,** because the encryption is bound to them. `@everyone` becomes `everyone`. Other roles
  keep the name that members and overrides use, which is their key or else their ID.
- **Nothing leaves the server.** An importer gets the database, the keys and the export. It can't queue
  a job, send mail or make a request, except that files go to the server's own storage. Verification also fails if a session, a job or an event exists.
- **Two answers for each permission.** Verification asks 2.0 what everyone may do in each channel. It
  compares that with a second copy of the 1.x rules, which reads the export and not the database.

## Add an importer for a feature

1. Find your tables in [`tables.rs`](../../rust/backend/src/import/tables.rs). Several features can
   each take a part of one table. Change the line if a part should belong to someone else.
2. Implement [`Import`](../../rust/backend/src/import/target.rs) for each part, and add it to your
   module with `.import::<Messages>()`. No other file changes.
3. Add rows for your tables to `tests/import/content.rs`, and check them in a test of your own.

```rust,ignore
struct Reactions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReactionRow {
    message_id: String,
    user_id: String,
    emoji_ciphertext: String,
}

impl Import for Reactions {
    const FEATURE: &'static str = "chat";
    const TABLE: &'static str = "reactions";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("messageId", "chat", "messages"),
        Reference::person("userId"),
    ];
    type Row = ReactionRow;

    async fn store(to: &mut Target, rows: Vec<Old<ReactionRow>>) -> Result<()> { /* insert */ }
    async fn compare(to: &mut Target, rows: Vec<Old<ReactionRow>>) -> Result<()> { /* read back */ }
}
```

- **References** decide the order, and are checked before your code runs. `needs` leaves the row behind
  if the other row is gone, and `may` drops only the field. `person` makes a closed account for someone
  whom 1.x had deleted. Use it for shared history. Use `needs_person` for what is personal.
- **Say what you don't store.** `leave` is for leftovers that nobody misses, `reject` for damage, and
  `pass` for a row that another part of the table takes. Everything else counts as stored.
- **Rows that name each other,** such as a reply and its thread, may come in any order. Store them
  first and connect them in `finish`. If the table can have millions of rows, name `parts` instead. Each
  gets a transaction of its own, and a run that stopped goes on with the next one. Don't rely on
  statistics there: the tables were just filled, and the server's role may not analyze them. Join by one
  unique ID and compare everything else after the join. With a channel, board or account in the condition
  too, Postgres may merge by that alone and compare all of its rows with each other.
- **Look up many IDs with `.persistent(false)`** if the table grows during the import, such as `import_rows`.
  Postgres could otherwise go on with a plan from when the table was small, and read all of it for each batch.
- **In `compare`,** read only what belongs to the rows of the batch. A query over a whole note or account
  would run again for each batch of it.
- **Numbers** are floats in 1.x. Use `Ms` for times, `Whole` for counts and `Mask` for permissions.
- **Sealed values** move as they are. `to.sealed` checks that one opens, and seals what 1.x had left
  open. Read stored files with `to.source().copy_object` on a blocking thread.
- **Rows that take long** can have a transaction of their own, with `const BATCH: usize = 1`.
- **Pictures and files.** `files` has made an attachment for each before you come. A profile names its
  picture by `avatarStorageId`, a card its files by their IDs. Name `("files", "members")` or
  `("files", "files")` in `AFTER` if you check that they are there. `files` also writes `profiles.avatar`,
  so insert a profile with `ON CONFLICT (user_id) DO UPDATE`.
- **Work that was planned** in 1.x, such as opening a scheduled call, comes back from your own records
  once the server runs. An importer can't queue it.
- If something should be compared as a whole, implement `Check` and add it with `.import_check`.

## Who imports what

Everything that 2.0 keeps: accounts, passwords, providers, second factors, sign-in and mail settings, the
workspace, its settings, owners and logo, members, roles, overrides, categories, channels, conversations,
bots' accounts and permissions, bans, invites, the audit log, the key registry, messages, threads, reactions,
read marks, files with their bytes, which message has which files, scheduled calls, guest links, transcripts
and their settings, bots with their code and tokens, webhooks, boards with their cards, comments and
activity, notes with their folders, tags and revisions, who had connected GitHub, the commercial license with
its reports, the server's other settings with the storage limits, bios and profile pictures, private notes,
devices, notification preferences, and the statuses that people chose.

Everything else stays behind on purpose. `tables.rs` gives the reason for each table, and the report
counts its rows. A table that isn't in `tables.rs` stops the import, unless it is empty. Then the report
names it.

**The files of a message** keep their IDs, also those of files that are gone. Messages that 1.x had deleted
come without any.

**The license** stays with the installation, because the workspace keeps its ID. An import, its verification
and a rehearsal never ask the licensing server. The real server asks when it starts, and sends the reports
that 1.x still owed.

**The push relay in the panel** stays behind, and the report says why: 1.x only showed it, and here it could
stop push that works. Set `PUSH_RELAY_URL` and `PUSH_RELAY_TOKEN` as on the old server.

## Before the real move

- Set `RELEASE` in `import/mod.rs` to the version and commit of the last 1.x release.
- Rehearse with an export of a live 1.x server. The tests use synthetic exports only, so they can't show
  how the real engine writes its archive, how a large one behaves, or that people really get in with
  Google, GitHub, Microsoft, Apple or SSO.
