# Attachments

Uploaded files: what messages and cards carry, profile pictures and the workspace's logo. The wire
types and every address are in [`aulora_api::attachments`](../../../crates/api/src/attachments.rs).
Files with a history are in [`files`](../files/README.md), and use this for their uploads.

## An upload

1. `attachments.start` checks the place, the name and the size, and makes a row in the state `open`.
2. `PUT /v2/attachments/{id}/{variant}/{index}` brings one part of 4 MiB, in any order and as often as
   needed. The server seals it before it leaves for the bucket. `attachments.progress` says what has
   arrived, so an upload goes on after an interruption.
   A part that comes once more takes the place of the first one, whose bytes stay in the bucket for some
   days. So it is only taken 30 times and then 30 times a minute, or as often as an owner lets people begin
   uploads, and while the quota has room for what is deleted.
3. `attachments.finish` checks that every part is there and settles the type from the first bytes.

An owner's quota counts an upload with its whole size and its preview from the start, together with every
version of a file that is kept. See [`room.rs`](room.rs).

Nobody but the uploader sees it until a feature attaches it. The limits are `UPLOAD_MAX_BYTES` (25 MB
without it), and `UPLOAD_RATE_LIMIT` with `UPLOAD_RATE_WINDOW_MS`: 300 uploads at once, and 10 more each
second. If only one of the two is set, the other is that of 1.x, 30 or 60000. The storage is
`S3_ENDPOINT_URL`, `S3_BUCKET`, `S3_REGION`, `S3_ACCESS_KEY` and `S3_SECRET_KEY`.

## A download

The addresses in an `Attachment` hold a sealed ticket for one file, one person and one session. They
end after five minutes and with the session. Access is checked when the ticket is made, when it is
used, and before each part of 4 MiB. One part that was already on its way can still arrive after
someone loses access.

**Memory is bounded, whoever reads.** Each download has at most one part in memory, and needs a place for it: 32 in
all, and 6 for each person (`DOWNLOADS` in [`mod.rs`](mod.rs), and [`seats.rs`](../seats.rs), which Drive uses too).
Whoever takes less than 64 KiB in 30 seconds loses the place, and the connection ends. A player asks for the rest by
itself. A request waits up to 30 seconds for a place, and then hears `unavailable` with a pause, after which every
client tries again. The logo is in memory once for everybody, because visitors without an account load it. One from
1.x that is too large for that needs a place, and visitors have 8 of their own, so that no stranger takes one from
people who have signed in. A visitor has as many as a person, and no network has more than three quarters of them.

Parts that come in have places of their own, 24 in all and 6 for each person, so uploads and downloads never wait for
each other. Nothing of a part is read before it has one. Each 64 KiB of it have 30 seconds to arrive. Whoever is slower
loses the place, also if a byte comes now and then.

The server serves one range per request. Only pictures, sound and video whose bytes are what they say
are shown in a page. Everything else, SVG and HTML included, is sent as bytes to save, and no response
may run a script.

**Whoever may not read a file gets `not_found`,** whatever the reason, so nobody learns from an ID that
there is one. Only uploading says `denied`.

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
| `max_bytes` | The largest file. An owner sets it in [administration](../administration/README.md), which keeps it. |

A `Holder` is your feature's name and the ID of your row. A file stays in the place where it was
attached first, and whoever reads that place reads the file. In a channel that starts with the message and
ends with it.

- **Chat** is connected by [`messages.rs`](messages.rs). A message takes its files with the rights of its
  author at that moment, or isn't sent. When it is deleted, they are gone for everybody but their
  uploader at once, also for an address that was already given out. A client describes the files with
  `attachments.get`.
- **Pictures of people:** upload for `Place::Profile`, then `attachments.setAvatar`. People keeps which
  picture a profile shows, and the sweep asks it. A replaced picture goes with the next sweep, and a
  removed one within a day.
- **The board** keeps a table of its own of what its cards show. So it doesn't use `attach`, and answers
  for its files in [`places.rs`](places.rs): `check`, `finished`, `shown`, `deleted` and `released`. A
  file that a card lets go of goes with the next sweep, and an upload that no card shows within a day.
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
While a database that a restore replaced is kept, `hold` gives nothing, so every byte stays.

After a restore, `adopt` takes over the uploads that the bucket has and the database doesn't know. They
count as deleted from then on, and go like the others.

An account that is deleted takes its unused uploads with it. What it shared stays, as in 1.x.

## Decisions

- **Parts of 4 MiB, each an object of its own.** The seal covers a whole object, so this is what makes
  ranges and resumed uploads possible without holding a file in memory.
- **A row before its object.** No object is ever stored that no row knows of. A key is random and never
  used twice, and a store that already has the key refuses the write.
- **Locks.** The policy first, then attachments by ID, then objects.

## The import from 1.x

[`import.rs`](import.rs) has the rows and [`import_bytes.rs`](import_bytes.rs) the bytes.
[The guide](../../../../docs/rust-redesign/import.md) says how an import runs.

| 1.x | `place`, `place_id` | Kept by |
| --- | --- | --- |
| `files.channelId` | `channel`, the channel | A row in `attachment_uses` for each message that isn't deleted |
| `files.kanbanBoardId` | `board`, the board | The board. Its importer writes `board_files` and `card_files` |
| `members.avatarStorageId` | `profile`, the person | `profiles.avatar`, which this importer sets. The attachment has the ID of the stored file |
| `server.logoStorageId` | `workspace` | A row in `attachment_uses` for the holder `workspace`, `logo`. The ID as for a picture |
| Neither | `own` | Nothing. It is an unused upload, and goes a day after the server starts |

- **First the rows, then the bytes.** Each stored file is one transaction. `attachment_imports` says
  which attachment waits for it, and what became of it.
- **Every file is sealed again, in parts of 4 MiB.** 1.x put one tag at the end of a file, so serving one
  would mean holding all of it. The first reading checks the export's digest and that tag, the second
  one opens the file. Names and the like keep their envelopes.
- **An object's name** comes from the stored file and a random value of this database. A run that goes
  on replaces what the last one left, and never touches what another database wrote to the same bucket.
- **What 1.x couldn't open** is still named, without content. The report lists it.
- **An SVG logo or profile picture is drawn once,** as a PNG whose longest side is 1024 or 512 pixels.
  [`drawing.rs`](drawing.rs) loads nothing. Words are set in DM Sans, which the program brings along,
  whatever their font was. It refuses letters that DM Sans doesn't have, pictures inside the picture,
  markers, patterns and a few effects, because the result would be another picture. It also refuses what is
  nested, repeated or painted too much. Such a file stays an SVG that can only be saved. The report has a
  line for each of these. Uploads aren't drawn: they are limited to PNG, JPEG, GIF, WebP and AVIF.

**After a change of the root key** [`reseal.rs`](reseal.rs) reads each object, seals it again and stores it
under a new name. `attachment_objects.key_version` says which version has sealed it, and is null for what
nobody has looked at. The old objects go like deleted ones, and the job waits for room when there are many.
