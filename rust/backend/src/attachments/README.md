# Attachments

Uploaded files: what messages and cards carry, profile pictures and the workspace's logo. The wire
types and every address are in [`aulora_api::attachments`](../../../crates/api/src/attachments.rs).
Files with a history are in [`files`](../files/README.md), and use this for their uploads.

## An upload

1. `attachments.start` checks the place, the name and the size, and makes a row in the state `open`.
2. `PUT /v2/attachments/{id}/{variant}/{index}` brings one part of 4 MiB, in any order and as often as
   needed. The server seals it before it leaves for the bucket. `attachments.progress` says what has
   arrived, so an upload goes on after an interruption.
3. `attachments.finish` checks that every part is there and settles the type from the first bytes.

Nobody but the uploader sees it until a feature attaches it. The limits are `UPLOAD_MAX_BYTES` (25 MB
without it), `UPLOAD_RATE_LIMIT` and `UPLOAD_RATE_WINDOW_MS`, as in 1.x. The storage is `S3_ENDPOINT_URL`,
`S3_BUCKET`, `S3_REGION`, `S3_ACCESS_KEY` and `S3_SECRET_KEY`.

## A download

The addresses in an `Attachment` hold a sealed ticket for one file, one person and one session. They
end after five minutes and with the session. Access is checked when the ticket is made, when it is
used, and before each part of 4 MiB. One part that was already on its way can still arrive after
someone loses access.

The server serves one range per request. Only pictures, sound and video whose bytes are what they say
are shown in a page. Everything else, SVG and HTML included, is sent as bytes to save, and no response
may run a script.

## Use it from another feature

Call these after your own checks. Each works in your transaction.

| Call | For |
| --- | --- |
| `attach(db, user, holder, place, ids, now)` | A message or a card takes files. Checks that the user may add files there. |
| `release(db, holder, only, now)` | It lets go of some of them or of all. You check that the caller may. |
| `held(db, holder)` | The files of one holder, in order. |
| `copy(ctx, ids)` | Forwarding: new attachments of the caller's own, with the same stored bytes. Attach them next. |
| `describe(state, db, reader, ids, now)` | What one reader sees, with addresses. For a stream's `hydrate`. |
| `take(state, user, id, max)` | All bytes of the caller's own upload, for a feature that stores them itself. Not in a transaction. |
| `max_bytes`, `set_max_bytes` | The limit an owner sets. Administration checks that an owner asks. |

A `Holder` is your feature's name and the ID of your row. A file stays in the place where it was
attached first, and whoever reads that place reads the file. In a channel that starts with the message and
ends with it.

- **Chat** is connected by [`messages.rs`](messages.rs). A message takes its files with the rights of its
  author at that moment, or isn't sent. When it is deleted, they are gone for everybody but their
  uploader at once, also for an address that was already given out. A client describes the files with
  `attachments.get`.
- **The board and profiles** keep a table of their own of what they show. So they don't use `attach`,
  and [`places.rs`](places.rs) has a function for each question of the uploads, which now has the
  answer for "nobody": `finished`, `shown`, `deleted` and `released`. Each names the function of
  theirs to call. The branch for `Place::Board` in `check` needs `may_upload` and `may_download`.
  Until then no upload for a board starts. What a card or a profile shows is asked about once a day, and
  whenever somebody discards a file.
- **Pictures of people** also need a command here, like `attachments.setLogo`: the caller's own image
  for `Place::Profile`, up to 4 MB, and then `people::set_avatar`.
- **The logo** is finished: `attachments.setLogo`, and `GET /v2/workspace/logo` for anybody.

**Backups.** A feature that puts objects into the bucket has a view `stored_objects_<feature>` with
`key`, `sha256` and `bytes` of the sealed object. A restore checks every object in these views. Here
that is `stored_objects_attachments`.

## What goes away

[`sweep.rs`](sweep.rs) runs every 15 minutes. It deletes uploads that paused for a day and files that
nothing has held for a day. Their bytes go seven days later, and only under `NoBackup::hold`: the shared
advisory lock `hashtextextended('aulora.backup', 0)`, which a backup holds alone. A backup has its own
copy of every object, so nothing depends on how many backups are kept. The seven days are for operators
who copy the database and the bucket by other means. Whatever else deletes objects uses the same two.

An account that is deleted takes its unused uploads with it. What it shared stays, as in 1.x.

## Decisions

- **Parts of 4 MiB, each an object of its own.** The seal covers a whole object, so this is what makes
  ranges and resumed uploads possible without holding a file in memory.
- **A row before its object.** No object is ever stored that no row knows of. A key is random and never
  used twice, and a store that already has the key refuses the write.
- **Locks.** The policy first, then attachments by ID, then objects.

## For the importer

Every row of `files` in 1.x fits, with its ID and time, those of boards too. Each stored file becomes one
part: `attachment_objects.record` is what its seal is bound to, the ID of the original upload, and that
ID with `:thumb` for a preview. `size` is the length before sealing, `bytes` and `sha256` are those of
the sealed object. Names keep the scopes of 1.x, so they aren't sealed again.

| 1.x | `place`, `place_id` | Kept by |
| --- | --- | --- |
| `files.channelId` | `channel`, the channel | A row in `attachment_uses` for each message, and an empty `idle_since` |
| `files.kanbanBoardId` | `board`, the board | The board. Its importer writes `board_files` and `card_files`. Here `idle_since` is the time of the import |
| `members.avatarStorageId` | `profile`, the person | The profile. The attachment's ID is the storage ID. `idle_since` as for a board |
| The logo | `workspace` | A row in `attachment_uses` for the holder `workspace`, `logo` |
| Neither | `own` | Nothing. It is an unused upload, and goes a day later |

Avatars and the logo weren't sealed in 1.x and have no row in `files`. The importer seals them, bound to
the storage ID, and takes size and type from the stored object.
