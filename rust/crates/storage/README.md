# Client storage

`aulora-storage` keeps one signed-in account's data on one device: cached
records and stream cursors, the ordered outbox, drafts, window layouts and the
message search index. Desktop, iOS and Android use the SQLite backend. The web
client uses the [deferred one](#storage-that-answers-later).

Nothing else uses this crate yet. `aulora-sync` still has its M0b journal.

## Use

```rust
let account = Account::new("https://chat.example.org", user_id)?;
let disk = SqliteBackend::open(app_data_dir, &account)?;
let mut store = Store::open(disk, VaultKeys(SystemVault), account, Options::default())?;
```

A `Store` is `Send` but not `Sync`. Its methods block on the disk, and opening
or clearing it can wait for a keyring prompt. Keep it on its own thread, not on
a UI thread or an async worker.

| Event | Call |
| --- | --- |
| Open | Check `persistence()` and `denied()` |
| Connection ready | `authorize`, then `retain` for each kind of stream, with those the server lists |
| Snapshot, events, older page | `snapshot`, `apply`, `history` |
| Send | `enqueue`, and `confirm_save` until it succeeds after `Uncertain` |
| A feature remembers something small, such as recent emojis | `save_setting`, and `setting` to read it |
| Every tick on a ready connection | `due`, then `sent` for each completed write |
| Ack, Conflict, Expired, Absent | `resolve` |
| Access to a channel removed | `purge` |
| Account denied | `deny` |
| Sign out | `sign_out` with a callback that revokes the server session |
| Foreground, and at least hourly | `lease` |

## Layers

- `Backend` is a small transactional interface over opaque cells. It has no
  paths, SQL, names or plaintext. `SqliteBackend`, `MemoryBackend` and
  `DeferredBackend` implement it.
- `KeyProvider` wraps the data key. `VaultKeys<SystemVault>` uses the macOS
  Keychain, Windows Credential Manager or Linux Secret Service. Android
  Keystore and iOS Keychain providers come from their app packages. A provider
  never has to reveal its platform key.
- `Store` does everything else once for all platforms.

Native backends, key providers and clocks have to be `Send`, so that a store can
move to its own thread. In Wasm they can hold browser handles.

## Storage that answers later

IndexedDB can't tell a synchronous call that a write is durable. A browser
loads all of the account's cells into `DeferredBackend::load` and opens the
store with its own clock. Reads and changes then use memory.

1. After each call that changes the store, take `pending_writes`.
2. Apply the batch in one transaction: clear if it says so, then every write.
3. When the transaction completes, call `written` with the batch's number. After
   a failure, call nothing and take `pending_writes` again.

A batch repeats everything that isn't confirmed, so a failed one can be dropped
and applying one twice does no harm. `enqueue` returns `Uncertain` until its
write is confirmed, and `due` returns `None` while the operation, its epoch or
an earlier answer isn't. A reload before the write loses an operation that was
never sent. A reload after it keeps the same ID. Incoming messages don't hold up
a send. `Purged::confirmed` and `cleared()` turn true once their writes are
confirmed.

Hold a Web Lock on the account while its store is open. Key providers are
synchronous too, so do any WebCrypto work before opening the store and give the
provider the result. The whole account is in memory, which still needs measuring
in a browser.

## Encryption

A random 256-bit data key encrypts each store. Only its wrapped form is stored.
The platform key that wraps it is new for every store, so data from before a
sign-out can't be opened later, even from a copy of the file.

Each record uses AES-256-GCM with a random nonce and its own table's key,
derived with HKDF-SHA256. The authenticated context is the account, schema
version, table, scope, key and position. A record that was edited, moved,
renumbered or copied from another account fails to open.

This doesn't detect a whole file, or one record, being replaced with an older
copy of itself. Someone who can run code as the user can also ask the keyring
for the key.

### What stays visible

Someone who reads the files without the key learns:

| Visible | Why it's needed |
| --- | --- |
| That a store exists, its size and file times | Unavoidable |
| A directory name derived from SHA-256 of the origin and account ID | Finding the store before there is a key. It confirms a correct guess of both |
| The kind of each record (`tbl`) and the schema version | Lookups, migrations and refusing a downgrade |
| A keyed hash (`scope`) shared by one stream's records. Drafts and search use different ones | Loading, replacing and purging one stream |
| A keyed hash of each record's key | Lookups |
| Each record's `position`: the message sequence, the outbox order or the segment number | Reading a page without decrypting the whole stream |
| The size of each record, and the order in which records were written | Unavoidable without padding |

So the number of cached messages per unnamed stream, their approximate lengths
and their sequence numbers are visible. Names, IDs, authors, times, text, search
words, drafts and the lease are not. Callers must keep `position` free of
meaning.

Record kinds are 1 metadata, 2 streams, 3 outbox, 4 drafts, 5 windows,
6 search segments, 7 deletion markers, 8 settings, and 32 upwards for collections.

### Without secure storage

If the keyring is missing or locked, the store runs in memory and
`persistence()` says so. `enqueue` then returns `Saved::MemoryOnly`. If an
earlier store exists, `waiting` is true. It stays untouched and reserved until
the keyring returns, and it may hold unsent messages, so tell the user.

A missing or wrong key is an error instead, because the data can't come back.
`Store::clear` starts again after the user agrees.

## Streams

Records, search entries and the cursor commit in one transaction. A repeated
event changes nothing. A gap applies what came before it and asks for a
snapshot. A snapshot replaces the stream's records and restarts its search
archive, because deletions during the gap are unknown. Deletion markers and
revisions keep an older page from restoring a record. `history` refuses a page
that the server read before the current snapshot.

`purge` hides a stream at once. It stores that access was revoked, and in a
second commit deletes the records, index, drafts and the user's unsent
operations. Then it empties SQLite's log. If only the deletion fails, or the app
stops in between, the stream stays hidden after a restart. Opening the store
tries again, and even a new snapshot is refused until the old content is gone.

`confirmed` is false if any of this failed. If the disk refused the revocation
too, the stream is hidden only in this process. After a restart it can be read
until `retain` runs on the next connection. The same goes for an earlier store
that waits for a locked keyring.

## Outbox

This follows the [send order](../sync/README.md) with the same tests: one order
for the account and profile, a durable epoch before the first transmission,
barriers for old epochs and history checks, five automatic requeues, and a
restart that keeps order and count. Operations are opaque bytes with a stream,
so later commands can use it too.

- `succeed` ends one operation and puts another in its place, in one step.
- `settle` ends one and writes a text into a draft slot, in one step. It is for work that the server
  has taken and somebody else can still refuse.
- An error from `enqueue` means nothing was saved.
- `Uncertain` means the commit started and its result is unknown. Nothing is
  sent until `confirm_save` succeeds.
- A server decision that can't be stored holds in memory. `due` stores it before
  the next transmission.

The [open M2 decision on late commits](../sync/README.md) is unchanged here.

One process owns a profile, through a file lock and SQLite's exclusive mode.
Windows of one app share the `Store`. Closing it unlocks the file explicitly, so
a helper process that starts at that moment can't keep the profile locked.

## Drafts and windows

`save_draft` needs the revision that the view last saw. If another view saved
first, it returns the current draft and changes nothing. Submitting clears the
draft in the same transaction that saves the operation, unless another view
changed it. A window stores its layout and tab descriptors. Descriptors accept
IDs only, not URLs, paths or text with spaces. Check access before opening one.

`set_aside` moves words that the outbox has no room for from their draft to another slot, in one step.
`forget_draft` removes a slot with its revision. Use it only for names that are never used again.

`Store::risks` lists what is lost if the app ends now: drafts whose last save failed,
for example on a full disk, and everything of a store that is only in memory. Each
entry stands for one text in one place. So whoever agrees to lose it agrees to
exactly that, and an app compares the list once more right before it ends.

A draft can have 1 MiB. Messages need far less, but the unsaved changes of an
open document are a draft too: with no connection, a day's work on a long
spreadsheet or text has to survive a crash. 256 KiB, the first limit, would cut
that off. A larger one would cost too much, because each save writes the whole
draft and a browser keeps all of them in memory.

`save_long_draft` and `long_draft` are for what can still outgrow that, such as
everything that a phone knows of a workspace with thousands of channels. They
split the text into parts of 1 MiB, up to 64 of them, and save all that changed
in one transaction. So the text from before stays whole until the new one is.
Only one view may write to such a slot, because it has no revision.

An operation in the outbox stays at 256 KiB, because the server takes no larger
request, neither on the socket nor over HTTP. Changes to a document that need
more are sent as an upload, and the operation names it.

## Search

Encrypted segments of up to 1,024 messages each hold a small inverted index.
The first search in a stream decrypts its segments into memory.

The alternative was a table of keyed token hashes in SQLite. It needs less
memory, but it shows how often every word occurs and which messages share words.
Word frequencies in ordinary language are enough to guess many of them, and
prefix search would need a hash for each prefix. Segments show only their number
and size per stream. The cost is memory and a delay on the first search. Both
need measuring on phones.

- Words are normalized with NFKC and lowercased, as in 1.x. Accents matter.
- Every word has to match, in any order. A word of two or more letters also
  matches longer words that start with it. Results are newest first. 1.x matched
  any word and ranked exact matches higher.
- Chinese, Japanese, Thai, Lao, Khmer and Burmese text is indexed as character
  pairs. A match can span two words.
- A search reads the newest segments first and stops when older ones can't
  change the page. After four million index entries it returns what it has and
  sets `cut_short`.
- `next_archive` hands out one archive page at a time, in the caller's stream
  order, with a pause between pages and a longer one after failures. A page and
  its cursor commit together.
- Editing or deleting a message rewrites its segment in the same transaction.
- Damaged segments are dropped and the archive starts again.
- A client can pass its own `Unicode`, as the web client does with the browser's.
  The store keeps the version that an index was built with. If that changes, with
  a new browser or a new Aulora, every archive starts again. Until it is
  complete, `search_progress` says so.

## Offline lease

Cached content is readable for 14 days after the last `authorize`, then every
read returns `LeaseExpired` until the server authorizes the account again.
Setting the clock back by more than five minutes also expires it. This is a rule
in the app, not in the encryption. The key is still in the keyring.

## Denial and sign-out

Both block the store in memory, write a `denied` marker, destroy the platform
key and erase the records. If SQLite can't delete, the files are truncated.
`sign_out` calls the server callback after the marker, and removes the files at
the end. A browser calls `deny`, stores the writes and then revokes the session. The directory and its empty lock file
stay. A crash at any point after the
marker leaves a store that finishes the clear when it's next opened. After a
denial, `authorize` starts an empty store with a new key.

Nobody opens the store of someone who signed out. So an app calls `SqliteBackend::mark` before it forgets the
sign-in, and at each start clears whatever `SqliteBackend::marked` finds, with `Store::clear_marked`.
`aulora-account` does both in `shelf::Place`.

`Cleared::confirmed` is false if any step failed, even if another step made the
data unreadable. Show `CLEAR_FAILED`.

The [accepted M0b storage limit](../../../docs/rust-redesign/architecture.md#m0b-delivery-lease-assumption)
still applies in one case. If the disk refuses the marker, the delete and the
truncation, and the key can't be destroyed either, the records survive without
a sign of the denial and the next start opens them. Unlike the M0b journal, the
store can then hold other members' messages. If only the key can be destroyed,
the records can't be read again.

Deleted data can remain in free disk blocks, snapshots and backups. It's
encrypted, and after sign-out its key is gone. App packages have to exclude the
store from device backups.

## Versions

SQLite's `user_version` covers the table layout and an encrypted store has its
own schema version. A newer value of either is refused without changes. Each
migration commits together with its version number.

`rusqlite` stays at 0.32 because `sqlx` in the server pins the same
`libsqlite3-sys`, and one workspace can link SQLite only once. That bundles
SQLite 3.46.0. It predates the fix for CVE-2025-6965, which needs SQL chosen by
an attacker. This crate runs fixed statements only. Upgrade both together.
