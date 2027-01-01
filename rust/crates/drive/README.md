# The files of an account

`aulora-drive` keeps the files of one account current for every native app: the lists, open files, what someone types
into them, uploads, downloads, Google Drive, and what the device keeps. It has no thread, clock, network, disk or view.
The rules for a single file are in [`aulora-client-files`](../client-files/README.md).

**Owner:** the files worker. [What an app has to build on it](APPS.md), on one page.

| Part | What it does |
| --- | --- |
| [`Drive`](src/drive.rs) | Everything together. It is told what happened, and answers with [`Out`](src/lib.rs) |
| [`Runner`](src/runner.rs) | Joins it with `Accounts`, so that an app only passes things on |
| [`ledger`](src/ledger.rs) | What is written down, and whether it is on the disk already |
| [`Keeper`](src/keeper.rs) | Does its work on the account's store, in the store's thread |
| [`List`](src/lists.rs), [`Search`](src/search.rs) | The open lists, and finding by name |
| [`Sheet`](src/file.rs) | An open file: content, versions, conflicts, links, and what isn't saved. The pages of a PDF have a view of their own |
| [`Change`](src/changes.rs), [`saves`](src/saves.rs) | A new name, place or reader; and new content, which has to arrive exactly once |
| [`uploads`](src/uploads.rs), [`loads`](src/loads.rs) | Files on their way, in either direction |
| [`Telling`](src/telling.rs) | Which question comes before others can read a picture or a film that somebody adds |
| [`passing`](src/passing.rs) | The same for one that is here already: the server looks at it, and `Drive::change` waits for the answer |
| [`Referred`](src/refers.rs) | What a file is called that something else leads to, such as a card |
| [`Google`](src/google.rs), [`Doc`](src/docs.rs) | Picks, links and notices; and open Google Docs, Sheets and Slides |
| [`unsaved`](src/unsaved.rs) | What the server doesn't have, before somebody signs out or deletes the account. Also without opening Drive |
| [`keeps`](src/keeps.rs) | What can be read without a connection |

## Use it

One `Runner` for each account, where its `Accounts` is, and one `Keeper` beside that account's store. `Runner::with` and
`Runner::call` let a view use the `Drive`, and everything returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go. On the desktop, `Access::run` does that.
2. `jobs` go to `Keeper::run`, in the store's thread and in their order. **What that returns goes to `Runner::back` in
   any case:** nothing leaves for the server before it. If the store can't run a job, `Job::lost` has the answer.
3. `disk` is work with files of the device, away from the main thread:
   - `Read`: these bytes of a chosen file, for `Drive::read`. Nothing if the file is gone or has changed since.
   - `Reserve`: an unfinished file for one download, that no other one gets. Its place goes to `Drive::reserved`.
   - `Write`: this part of a download at its place, for `Drive::wrote_part` with the sum of all until there. A view has no
     place, and says `Drive::wrote`. Only after `is_last` may anybody take it for the file. If the disk has all of it and
     can't give it its name, say `Drive::not_named`, and not that the part went wrong: that one is deleted.
   - `Look`: after a restart, whether what was written is there, for `Drive::there`. `None` if it isn't sure whose that is.
   - `Free` and `Drop`: a copy, or an unfinished download, that nobody needs any more.
4. `says` is for the views, in order.
5. `wake` says when to call `Runner::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` on to `Runner::told`. When the workspace's channels change
and `Lists::has_all_channels` says yes, call `Drive::channels`, also with none. It erases the lists of those that are
gone. Once the account's standing is `Outside`, call `Drive::leave`: nobody else says so if it happened while the app was
closed. Both can come before the store has answered, and words that weren't saved are still offered with `Say::Rescue`.

Lists, files and Google documents are opened by each view and closed by each. All views share them.

## What it holds to

- **Nothing typed is lost.** It is written down before it leaves, and is sent again under the same ID, also after a
  restart and without the file being open. If somebody was faster, nothing is saved until the person has looked. When
  access ends, `Drive::rescued` has the words until somebody has taken them, also if nobody had the file open.
- **A person's text stays theirs after somebody else was faster.** All of it is kept with the draft, against its own
  version (`Sheet::own_text`), also after a restart. The views show the other version then, and nobody types into that
  (`Sheet::is_apart`) before the person has put theirs over it (`Drive::put_over`), saved it beside, or dropped it. If it can't
  be put over the other one, nothing changes. What they add to a version that is saved beside goes into that one too, and
  only then they are asked to decide.
- **Nobody guesses what stands in a line that two have changed.** If the server has put others' changes into the first part
  of what somebody typed, the rest is only added (`How::Add`) if it is about other lines. What a button offers counts only
  for the version that it was shown with (`PutOver`).
- **What waits behind a save in a Google document goes on by itself only if nobody else was there.** Google can't always
  prove that. Then the document is read again before anything else leaves, and compared with what they had on screen and what
  they have saved. If nothing else is another, what
  waits leaves for that version, and so does a cell that is still open. Otherwise they are asked, once. Until then
  `Doc::saving` says that it isn't saved, and `Drive::unsaved_mark` counts it. In a spreadsheet only a formula
  waits for that: the server compares a plain value itself. A row, a column or a sheet that goes is never sent again by
  itself, since it takes along what nobody has seen here. After a restart nobody knows what was on screen, so
  the server says whether somebody has to look.
- **No part of a spreadsheet that somebody has looked at is left out without a word.** Of a formula, the parts that it reads
  are read again, with the one that it is typed into. If its words don't say what it reads, all parts that they have seen are. No
  more than four are read for that. If it would take more, or if the app had to let go of one of them, they are asked. The
  question says which sheet is another one. A part that was seen in an older version than the one that the formula goes to is
  read again, too: the server would take it for the newest.
- **In a presentation nothing goes on by itself from a revision that Google hasn't proved.** Two slides that look the same can
  have changed places, and what is read here doesn't say so.
- **What can't be written down is refused at once.** A record has 1 MB, so `Drive::decide` takes no more than `MOST_DECIDED`.
- **A download never touches a file that isn't surely its own.** Its record has the place and a sum of what it has written.
  After a restart the app compares both, and if they don't fit it begins again somewhere else.
- **A file that is there as a whole is never deleted because something went wrong.** If the disk can't give it its name, the app
  says so with `Drive::not_named`, and people are told to rename it. Only `Drive::cancel` takes it away then.
- **Everything that is on its way has a record of its own,** with its ID, what it is based on, its place on the disk and
  how it stands. **The network comes only after the store has said that the record is on the disk.** So a restart at any
  moment knows of it. If the device can't write, nothing leaves, and `Drive::is_unkept` says so.
- **Nothing is made twice.** A file that is made, a new version, and a decision keep their ID until there is an answer.
  An edit whose outcome nobody knows isn't sent again by itself, also after a restart, and what others wrote over it
  stays until somebody has looked.
- **Whoever may only read from now on keeps what they typed.** Before anything of a file goes, `Open` has to say that they
  can't read it any more.
- **Two versions of a file on the device never end up in one upload.** It is read once more before a file is made of it.
- **Nobody new reads a picture or a film that says where it was taken,** unless the person wants that. `Drive::change` can't be used
  without the question. If nobody could look at the file, nothing is shared.
- **What somebody typed before a restart comes first.** A file can be shown before the store has given that back
  (`Sheet::is_unread`), but nobody can change it until then. A view that shows it already takes it over once it is there.
- **What the device can't read isn't nothing.** Such a draft is `Sheet::is_unknown`: it is asked for again, after a while and
  with each connection, and nothing takes its place. Only `Drive::start_without_draft` gives it up, after somebody has
  chosen that. As long as nobody knows what was on its way before a restart, nothing new is written down either.
- **Words are read before they are erased.** If access ends while a draft can't be read, the file disappears from the screen
  at once, and the device is asked five times more, for about a quarter of a minute. Only then the draft goes unread, and the
  person is told. This is also so for all files of a workspace that somebody has left.
- **Before the app ends, call `Drive::rest`,** and wait until the store has done all of its jobs. The newest words can
  still wait for the write before them, and then they are in the last of these jobs.
- **When access ends, everything goes at once,** on screen and on the device. Only `News::Closed`, "not found" and
  "denied" mean that. A lost connection never does.
- **What is still on screen is back when the access is.** The server closes a stream for good and says nothing when access
  returns. So a file, a list or a Google document with a view is asked for again: at once with a new connection, a new list of
  channels, or another sight of the file, and else after 5 seconds and then longer and longer, up to about five minutes. It
  stays gone until the server has said yes.
- **Everything says how old it is,** with `Fresh`. What isn't saved yet says so with `Sheet::saving`.
- **Renaming, moving, sharing and deleting need a connection.** Without one they are refused at once, since nobody knows
  what the file is like when there is one again. Uploads, downloads and typing wait.

## What the device keeps

The latest 20 files that someone read, and up to 100 that they chose, as the server read them out: text, tables, documents
and slides up to 1 MB. Pictures and PDFs aren't kept, and `Drive::keep` says so. Everything is in the account's sealed
store, and goes when access or the account does.

## No folders

The server has none. What someone adds as a folder is one batch, which can be paused, given up and tried again as a whole.
Its files lie beside each other, and those of the same name get the name of their folder added.
