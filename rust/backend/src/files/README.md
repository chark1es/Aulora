# Files with a history

Files of every kind with every version they ever had, and Office files and PDFs that are the same in
Google Drive. The history is [`rust/files`](../../../files/README.md) and the sync
[`rust/files/sync`](../../../files/sync/README.md). This module mounts both. The wire types and every
address are in [`aulora_api::files`](../../../crates/api/src/files.rs).

| File | What is in it |
| --- | --- |
| [`host.rs`](host.rs) | What the log asks the server: sessions, access, names, events |
| [`rights.rs`](rights.rs) | Who may do what with a file |
| [`act.rs`](act.rs) | Create, save, view, edit, restore, resolve, and downloads |
| [`asked.rs`](asked.rs) | What a request asked for, kept with the version that came of it |
| [`edit.rs`](edit.rs), [`engines`](engines/README.md) | What an editor is, and the document engines in their worker process |
| [`pages.rs`](pages.rs) | Pages of a PDF as pictures, for clients without a renderer |
| [`change.rs`](change.rs) | Rename, move, share, delete and bring back |
| [`list.rs`](list.rs), [`search.rs`](search.rs), [`stream.rs`](stream.rs) | Queries, finding by name, and live news |
| [`native.rs`](native.rs) | Google Docs, Sheets and Slides: a list, a look, and copies |
| [`live`](live/README.md) | Google Docs, Sheets and Slides read and edited in Google |
| [`tells.rs`](tells.rs) | Whether a picture, a film or a sound says where it was taken, and a copy that doesn't |
| [`picked.rs`](picked.rs) | What somebody picked in Drive, and copies of it |
| [`drive.rs`](drive.rs), [`grants.rs`](grants.rs) | Google Drive, and the connection to it |
| [`keep.rs`](keep.rs) | Retention, purging and deleted accounts |
| [`restore.rs`](restore.rs) | What a restore calls |

## Who may use a file

- The **owner** does everything.
- **People it is shared with** read it, or read and edit it, wherever it is.
- In a **channel**, whoever sees the channel reads it, whoever may send files there edits it, and
  whoever manages messages there may also rename, move, share and delete it.

Everybody has to be a member of the workspace. A timeout leaves reading. An archived channel takes no
changes from it. A server's owner has no way into a private file.

## What a file is

**The bytes decide,** and never what somebody claims or the ending of the name. A new file is kept as what the client
takes it for if its bytes agree. Otherwise it becomes what they say: a picture, a PDF, a film or a sound, or else `other`.
So nothing is turned away for its kind. A new version has to be of the file's kind. For `other` that is anything.

| Kind | What the server does with it |
| --- | --- |
| Office files, PDFs, pictures, text | Shown and edited by [the engines](engines/README.md), in their own process |
| `film`, `sound` | Handed out with the type that its first bytes name, as in messages. No program here opens it |
| `other` | Only handed out to be saved, as `application/octet-stream`. No program here opens it, and no page shows it |

Every download has `nosniff`, a policy under which no content can run anything, and the name without any other
characters than plain ones, beside the whole one in its encoded form.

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

At most four changes hold a whole file in memory at once, and sixteen downloads a part of about a MiB each. Others wait
up to 30 seconds. A download checks access again after every MiB. A file has at most 100 MB, or less if the upload limit
is lower: see [what it takes to raise that](../../../BACKLOG.md#larger-files-in-drive).

## Viewing and editing

`New` makes an empty file. `View` says what a version holds, and `Edit` changes it and saves a new
version. The words for both are in [`aulora_api::documents`](../../../crates/api/src/documents.rs) and
the same for every client. How the engines run is in [their README](engines/README.md).

**Views come in parts** of about 1 MiB of JSON, 64 MiB in all. The server keeps them for five minutes,
128 MiB at most, so that the next part doesn't read the file again. Access is checked for every part.

**An edit counts places in the version it names.** If that isn't the current one any more, the edit is
made to both. In the old one it has to be right, or it is refused for its own sake. In the current one
each place is looked up again, and it has to be the same thing: a paragraph with the same text, a slide
that is where it was or unchanged, a cell in a sheet whose rows and columns haven't shifted. Then the
result is a version over the current one, and `merged` says that somebody else's changes are in it.
Anything less certain is `Moved`, with the current version and the reason. Nothing is saved then, and
the client still has what was typed. It can show the current version and make the change again there, or
send it with `beside`, which saves over the old version and leaves a conflict to decide, as a stale
save does. More of that version, sent with `beside` too, goes into it as well, also what would fit into the
current one: the person decides over all of it at once. A picture never fits another one.

Edits of one file wait for each other in this process. What saves in between by another way, such as
Drive or an upload, makes the edit a conflict, and neither is lost.

**At most once.** `file_edits` keeps a keyed digest of what was asked under a save ID, and the log's
receipt what came of it. Both are written in one step, so there is no digest without a version. A repeat gets
the same answer, at any time and whatever is current by then. The same ID for something else is refused. A
refused edit leaves its ID free.

`file_asked` does the same for a new file, a save, a restored version and a merged one. Their bytes come from an
upload or an older version, and an upload is gone a day after its last use. A device that comes back after that
still gets its answer, because the request is looked up before the bytes are.

**One version of two.** `Decision::Edited` ends a conflict with one of the two versions and steps over it. The editor
gets both, and refuses a step that would mean something else there, such as a formula that reads cells which are
elsewhere in the other one. The server's own editor writes the file, as for an edit, and a repeat gets the same
answer. Both versions have to be the ones that the client names. If either has moved on, nothing is written.

**Results of formulas** say with `differs` that LibreOffice may show something else, and with `unknown`
that and why the result can't be told here. `staleCharts` says after an edit that charts or pivot
tables still show the old numbers until Excel opens the file. An app has to say all three.

A PDF's text and its places aren't in a view. The desktop draws the pages from the bytes, and selects with
the library that draws them. Other clients ask the server for both.

## Pages of a PDF

[`pages.rs`](pages.rs) draws them for the web, iOS and Android, so that none of them has to bring a renderer. `of` says
of what: a version of a file, or a PDF that a message or a card carries. Notes carry no files.

| Request | Answer |
| --- | --- |
| `GetPages` | The size of every page, and an address for the pictures |
| `GET {url}/{page}/{width}` | A picture of one page, at least that wide, up to 2,048 pixels |
| `GetPageText` | What the page and its fields say, with the place of every letter, to select, search and read aloud |

- **PDFium never runs in the server's process.** It is C++ and reads files from strangers. Each open file has a
  process of its own, which gives up files, network, programs and unlisted system calls before it gets the
  file: see [`rust/pdf-pages`](../../../pdf-pages/README.md). On a system that can't close it, it gets no file and no
  page is drawn: that needs seccomp filters.
  Nothing it gives back is saved in a file: the server makes the picture from bare pixels.
- **Two processes at most**, and one on a machine with less than 2 GB. Each has 256 MiB and twice the size of
  its file, out of [the memory that the document engines have too](engines/README.md#memory), so `DOCUMENT_MEMORY_MB`
  is the limit for all of it. It stays for a minute after the last page, so that the next one doesn't load the file
  again, or until an engine waits for that memory.
- **Nobody holds up everybody else.** One person has one process at a time, and only while it works: their other
  requests wait before that, and so does reading the file. A turn begins nothing new after 15 seconds, so whoever waits
  gets the next one. Each person has 240 answers at once and 600 a minute. A page or a file that a process failed at
  isn't tried again for two minutes, unless there is a new version.
- **Memory is bounded, whoever reads.** 32 pictures go out at once, and 6 of them to one person. Each takes its place
  before it is drawn or found. Whoever takes nothing for 30 seconds loses the place and the picture, as with downloads:
  see [`seats.rs`](../seats.rs). Of the pictures out of presentations, which
  [`images.rs`](images.rs) gives out, 8 go out at once and 2 to one person: each can have 20 MiB.
- **Nothing is stored.** The latest pictures stay in memory, 32 MiB for five minutes, by version and width.
  All of them go, and the open processes with them, as soon as anybody's access changes on any server or a file
  is deleted. So nothing has to be sealed, limited in the bucket, or deleted with the file. A page costs 30 to 80 ms, and
  a map of 100,000 lines half a second.
- **Access** is checked for each request, also if the picture is still in memory, and once more after drawing.
  The address ends after five minutes and with the session, as for downloads. For an attachment the rights are those of
  its download: whoever reads the channel or the board, and once its last message is deleted only its uploader. Every
  server hears of that at once and drops its pages. Guests of a call read no attachments, and so no pages.
- Text comes as WebP without any loss, and scans and photographs as JPEG.

`PDF_PREVIEWS=false` turns it off. `aulora doctor` draws an empty page and says whether that works, and what
keeps the process in.

**Fonts.** Two are in the image, for files that name a font without bringing it: one for Chinese, Japanese and Korean,
and one for Greek, Cyrillic and Hebrew. Arabic has none, since PDFium doesn't join its letters. If
characters are missing all the same, `PageText::missing` says so, and the viewer has to say it beside the page.

**Not here:** filling in forms, whose fields are drawn as they are, links, and files with a password.
Word, Excel and PowerPoint: the engines say what is in a file, and not where it goes on a page.

## Seams for other packages

**Connections** are joined. They implement [`Grants`](grants.rs) and call `use_grants` if the server has a
client for Drive: `owns` says whether a
connection to Drive is the caller's own, and `token` gives an access token, which is their
`seams::drive_token`. The engine's grant refers to the connection's ID. Without this nothing can be
linked, and everything else works. Their seams call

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
held, files can be read and not changed, and the Drive jobs don't run: the adapter doesn't use `state.outbound()`, so a client that reaches
nobody wouldn't stop it. `turn` and `sync` in `drive.rs` ask `state.held()` first.

**The switch.** They also ask whether the `drive` addon is on. While it is off, the engine rests, its links
and its journal stay, and nobody links or decides anything. See
[Turning a service off](../connections/README.md#turning-a-service-off).

## After a restore

Restore calls [two functions](restore.rs) on the copy, before it takes the live database's place. They
need the pool, the keys and the settings, and no running server.

1. `files::mark_restored(pool)`, as soon as the tables are filled and migrated. Nothing can be saved or
   collected from then on, and nothing goes to Drive.
2. `files::verify_restore(pool, keys, settings, accepted)`, once the bucket's objects are back. It reads
   every object that a version needs. If all are whole, it ends the uploads that were in flight, and
   files are open again: `Checked::Open`.

If some are missing or altered, it changes nothing and gives `Checked::Lost` with all of them: the
object's key, its file, its versions, and whether one is the current version. A forced restore shows
that list, and calls it again with the keys that the operator gives up. One loss that isn't among them
keeps files closed. A key that turns out to be fine is not given up. The affected versions stay in the
history as lost, and the file opens with that reason and without an address for its content. Anybody who
may edit it can restore an older version or save a new one. This can't be undone, except by restoring
again. A linked file whose lost version Drive doesn't have yet stops until it is saved again.

An error means that the storage, the database or a key didn't answer, which says nothing about the
files. Run it again.

- A restore onto the same installation after a failed update needs neither, because nobody wrote since
  the backup. Going back **later**, when people have written, needs both.
- `mark_restored` says that this is a restored database, so never call it on a live one.
- Both databases use one bucket, and what the restored one doesn't know counts as left over. So no object
  may be deleted while the replaced database exists. `NoBackup::hold` keeps that rule, and every deletion
  here goes through it. `files::measure` then gives those objects their size, so that the quota sees them.

## Place and camera data

Drive keeps what somebody uploaded, so nothing is taken out of a file by itself. Before a file goes where others
can read it, a client asks the person, if it says something. For a new file the device looks. For one that is
here, the server does, so that no client has to fetch it for a question:

- `GetTells` looks at the current version and at every other one that is kept, because whoever may read a file can
  open all of them. A picture that was cropped here says nothing any more, and its first version still can. Only
  people who may read the file get an answer.
- Its answer says how many versions there were. `Share` and `Move` bring that along, and if somebody new could read the file
  after them, it has to be the number under the lock. So no version slips in that nobody has looked at, also not a
  conflict beside the current one.
- **Known:** somebody who adds a photo to a file that is still private isn't asked about its place, also if another device
  shares the file while the photo is on its way.
- `CopyClean` makes a new file of one version without that data. The caller has to be able to read the one and to
  add files at the other's place. A file that can't be cleaned for certain is refused.
- Films and sounds are looked at too, and so is `other`, because a photo from a phone can be one, such as a HEIC. Whatever
  can't say such things, such as an archive, brings no question.

`CopyDrawn` makes a file in the same way out of one version of a PDF, with its highlights and drawings as a part of the
pages. Comments stay comments, and so does a mark that somebody has written something to. It is always the caller's own, and they share it like any other file.

[`client-clean`](../../../crates/client-clean/README.md) looks and cleans. It is safe Rust without dependencies, reads at most
256 KiB at once, and decodes nothing, so it runs in this process, away from the requests. At most 100 versions and
200 MB are looked at. What is beyond that, damaged or unknown counts as unsure, and never as clean. Office files and PDFs
aren't looked at: their authors and the pictures in them stay.

## Google Drive

Before a file is linked, a client shows the text of `files.driveTerms` in full: what is pinned in Drive
for good, what can't be detected, and that a conflicted copy can stay visible for up to 90 minutes to
somebody who lost access. The link carries the ID of that text, and an old one is refused.

What somebody picked is theirs alone. `GetPicked` asks Drive for each name and says whether the file can be
linked, copied or neither. Only Office files and PDFs can be linked. Of every other kind there is only a copy, and
`why` says so. A pick ends after a day, and `Link` and `Import` refuse a file without one.
`Import` makes a copy that has nothing to do with Drive afterwards. A repeat of it gets the first answer, also
if the file in Drive is another one by then. Google Docs, Sheets and Slides have [actions of their own](#google-docs-sheets-and-slides).

The engine's jobs run in the server's queue: `files.drive` once a minute, and `files.drive.now` after a
save or a decision. The engine has claims and a journal of its own, so two turns at once do no harm.

A file in a channel can only be linked by somebody who manages the workspace: everybody in the channel
then writes to that Drive file in the name of the account's holder. When a file's readers change, the link
stops until **that holder** approves the new ones, and in a channel they have to manage the workspace too. They
get a notice of the kind `access`, and only they get the `audience` that approving takes.

**Who counts as a reader** of a file in a channel: in a private one, or one that only some roles see, each person
who sees it, and whether they may add files (`access::insiders_of`). So somebody who comes in stops the link. In a
channel that everybody in the workspace sees, it is the channel as such, or each new member would stop it. The
terms that are shown before linking say so. A timeout ends by itself and changes nothing.

The adapter has HTTP connections of its own. An upload to Drive must never be sent twice by any layer,
and the server's shared client can't promise that.

`AULORA_DRIVE_ENDPOINT` names a stand-in for Google in tests. It works only for `http://127.0.0.1:`.

## Google Docs, Sheets and Slides

They stay in Drive. **A look and a copy never write to one.** Only [an edit](live/README.md) by the person
does. A person puts picked ones into a list of their own. Nobody else sees that list, and every request
goes out with that person's access.

- **A look** (`ViewGoogle`) shows what Google writes as an Office file. The bytes are shown like any other
  Office file, kept in memory for some minutes and never stored.
- **A copy** (`CopyGoogle`) is a new file here, as Word, Excel, PowerPoint or PDF. Whoever may read that file
  reads what the document held at that moment. They see that it is a copy, and not of which document.
- **Fetched again** (`RefreshCopy`), the copy gets a new version, if the document has changed since. The person
  who made it asks for that. If somebody has changed the copy meanwhile, both versions wait for a decision.
- **Google exports at most 10 MB**, and nothing if the document's owner forbids copies. A Doc can still be read and edited, see below.

What counts as a change is `modifiedTime`. The bytes can't tell: two exports of one document are never the same.

## Search

Names are sealed, so there is no index of them. `files.search` opens up to 2,000 names a request, latest
files first, and says where the next one goes on. Nothing opened is kept.

## What goes away

- `FILE_RETENTION_DAYS` removes the content of versions that were replaced longer ago than that, at
  least 30 days. Without it every version stays. The history always keeps its entries.
- A deleted file can be brought back for 30 days. Then its content, its name and the digests of its
  edits go.
- Bytes stay for seven days, and are deleted only under `NoBackup::hold`. See
  [attachments](../attachments/README.md#what-goes-away).
- With an account go its private files. One that others may edit becomes the first one's among them.
  What is in a channel stays.

## Decisions

- **The engine's tables are the server's**, in migrations 1300, 1301, 1315 to 1317 and 1319, with the prefixes `file_` and
  `drive_`. Access is checked, the version written and the event sent in one transaction, foreign keys
  hold between them, and the serving role, backups and the installer need no special case.
- **Digests are keyed.** Nobody can confirm from a copy of the database that a file is a certain known
  document. The key is version 0 in `file_keys`, sealed by the server's own key. It never changes,
  because repeated saves are recognized by it. Visible are only a file's length, whether two versions
  are alike, and the digest of each sealed object, which backups need.
- **Names are sealed**, with the file's ID.
- **Locks.** The save's receipt, the log's gate, the policy, the file's row, heads by ID, objects by
  key, then streams by name.
