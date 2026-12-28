# The files of an account

`aulora-drive` keeps the files of one account current for every native app: the lists, open files, what someone types
into them, uploads, downloads, Google Drive, and what the device keeps. It has no thread, clock, network, disk or view.
The rules for a single file are in [`aulora-client-files`](../client-files/README.md).

**Owner:** the files worker. [What an app has to build on it](APPS.md), on one page.

| Part | What it does |
| --- | --- |
| [`Drive`](src/drive.rs) | Everything together. It is told what happened, and answers with [`Out`](src/lib.rs) |
| [`Runner`](src/runner.rs) | Joins it with `Accounts`, so that an app only passes things on |
| [`Keeper`](src/keeper.rs) | Does its work on the account's store, in the store's thread |
| [`List`](src/lists.rs), [`Search`](src/search.rs) | The open lists, and finding by name |
| [`Sheet`](src/file.rs) | An open file: content, versions, conflicts, links, and what isn't saved. The pages of a PDF have a view of their own |
| [`Change`](src/changes.rs), [`saves`](src/saves.rs) | A new name, place or reader; and new content, which has to arrive exactly once |
| [`uploads`](src/uploads.rs), [`loads`](src/loads.rs) | Files on their way, in either direction |
| [`Telling`](src/telling.rs) | Which question comes before others can read a picture that somebody adds |
| [`passing`](src/passing.rs) | The same for one that is here already: the server looks at it, and `Drive::change` waits for the answer |
| [`Referred`](src/refers.rs) | What a file is called that something else leads to, such as a card |
| [`Google`](src/google.rs), [`Doc`](src/docs.rs) | Picks, links and notices; and open Google Docs, Sheets and Slides |
| [`keeps`](src/keeps.rs) | What can be read without a connection |

## Use it

One `Runner` for each account, where its `Accounts` is, and one `Keeper` beside that account's store. `Runner::with` and
`Runner::call` let a view use the `Drive`, and everything returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go. On the desktop, `Access::run` does that.
2. `jobs` go to `Keeper::run`, in the store's thread and in their order. What that returns goes to `Runner::back`.
3. `disk` is work with files of the device, away from the main thread:
   - `Read`: these bytes of a chosen file, for `Drive::read`. Nothing if the file is gone or has changed since.
   - `Write`: this part of a download, for `Drive::wrote`. Only after `is_last` may anybody take it for the file.
   - `Look`: after a restart, how much of an unfinished download is there, for `Drive::there`.
   - `Free` and `Drop`: a copy, or an unfinished download, that nobody needs any more.
4. `says` is for the views, in order.
5. `wake` says when to call `Runner::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` on to `Runner::told`. When the workspace's channels change,
call `Drive::channels`, which erases the lists of those that are gone.

Lists, files and Google documents are opened by each view and closed by each. All views share them.

## What it holds to

- **Nothing typed is lost.** It is written down before it leaves, and is sent again under the same ID, also after a
  restart and without the file being open. If somebody was faster, nothing is saved until the person has looked. When
  access ends, `Say::Rescue` offers the words, once.
- **Nothing is made twice.** A file that is made, a new version, and a decision keep their ID until there is an answer.
- **Nobody new reads a picture that says where it was taken,** unless the person wants that. `Drive::change` can't be used
  without the question. If nobody could look at the file, nothing is shared.
- **When access ends, everything goes at once,** on screen and on the device. Only `News::Closed`, "not found" and
  "denied" mean that. A lost connection never does.
- **Everything says how old it is,** with `Fresh`. What isn't saved yet says so with `Sheet::saving`.
- **Renaming, moving, sharing and deleting need a connection.** Without one they are refused at once, since nobody knows
  what the file is like when there is one again. Uploads, downloads and typing wait.
- **A file that changed on the device while it was sent** isn't sent half old and half new. The person chooses it again.

## What the device keeps

The latest 20 files that someone read, and up to 100 that they chose, as the server read them out: text, tables, documents
and slides up to 1 MB. Pictures and PDFs aren't kept, and `Drive::keep` says so. Everything is in the account's sealed
store, and goes when access or the account does.

## No folders

The server has none. What someone adds as a folder is one batch, which can be paused, given up and tried again as a whole.
Its files lie beside each other, and those of the same name get the name of their folder added.
