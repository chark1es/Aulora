# Drive in another app

What an app has to build so that somebody can use their files in it. [`README`](README.md) says how the shared state is
called, and [the desktop's screens](../drive-gpui/README.md) show one way to draw it.

**Phones use `aulora-drive`.** One `Runner` for each account, one `Keeper` beside its store.
**The web uses only [`aulora-client-files`](../client-files/README.md),** which has the rules without a store and an account.
It reads the code here to do the same in the same order.

## What the shared state does by itself

| | |
| --- | --- |
| Lists, search, open files | Follows the streams, asks for the rest, and says how old it is (`Fresh`) |
| Uploads and downloads | Parts, pauses, going on after a restart, names that are still free |
| New files, versions, copies | Each arrives once, also if the answer was lost or the app ended |
| Rights | `Change::allowed` and `Rights` say what to offer and why not. The server checks again |
| The end of access | Everything of the file goes, on screen and on the device |
| Before others can read a picture that is here | Asks the server what it says, and holds the change back |

## What the app gives

| | |
| --- | --- |
| **Network** | Whatever carries out the `Do` of `Accounts`. Drive has no connection of its own |
| **Clock** | `Now`, and a timer: after `Step::wake` milliseconds call `Runner::tick`. The last one counts |
| **Store** | The account's sealed store. Give it the `jobs` in their order, in its own thread, and pass on every answer: nothing leaves before it |
| **Disk** | `Disk::Read`, `Reserve`, `Write`, `Look`, `Free` and `Drop`, away from the main thread |
| **Picker** | The system's, for files to add and for the place of a download. What comes back is a `Source` |
| **What it can do** | `Can`. **An app that only shows files gives `edit: false`** and `pdf: Pdf::Server`. Then no file says that it can be changed, and `Shown::why` says "You can change this file in the desktop app." |

**A phone can end the app at any moment.** That is enough: keep a copy of a picked file under `Source::source`, and give its
bytes whenever `Disk::Read` asks, also after a restart. Give nothing if it isn't the same file any more.
- Delete a copy after `Disk::Free`. At the start, delete those that aren't in `Drive::sources`, but only once
  `Drive::is_ready` says yes. Before that the list isn't here yet, and every copy would go.
- What was added is written down at once. A copy without an upload can be one from the moment before.
- An upload is read twice: before a file is made of it, every part is compared with what was sent.
- A download gets a place of its own with `Reserve`, before its first part. With `To::View` there is none, and it begins
  anew after a restart.

**Memory.** Text, tables, documents and slides come as a whole in `Sheet::content`. A file has at most 100 MB.
- **A film or a sound** plays from `To::View` while it loads. Say with `Drive::wrote_and_wants` which part comes next: the
  one that the player waits for. Call `Drive::cancel` once all of them are here, since only the app knows that.
- **`Format::Other` has no preview.** Show its name and size, and offer to save it. Never open one by itself.
- Draw only the rows in view. [`look::lines` and `look::tables`](../client-edit/src/look.rs) make plain lines and cells of
  every kind. A table has all its rows and columns, up to a million and 16,384, so draw only the columns in view too.
- Pages of a PDF aren't in here. [`pages::Column`](../client-files/src/pages.rs) says which are in view and which pictures
  to load. [The desktop's view](../pdf-view/src/pages.rs) shows the order. Let go of pictures that are out of view.
- A sheet of Google comes in windows: `Drive::show_cells`.
- `To::View` keeps a picture in memory. For a large one use `To::File`, and let the system make it small.

## What a person has to answer

Nothing is chosen beforehand, and going away means no.

| When | What to show | Then |
| --- | --- | --- |
| **They add a file where others can read it** (`others_read`), or over one that others read | Look at the original first, with `aulora-client-clean`. Give what it says to `Telling`, and show `Telling::ask` until it is `None` | Send what `Telling::takes` says. No byte leaves before that |
| **They move or share a picture that is here** | `Say::Asks` with the number of the change. Show `Drive::asks` | `Drive::answer`. After `Take::Clean`, `Say::Saved` names the copy: say that there are two files now |
| **They have typed something, and others were faster** | `Sheet::stop`, and what they did | `go_on`, or `save_beside` |
| **The same in a Google document** | `Doc::stop`, and once `Doc::is_beside` says yes, both beside each other with `aulora_client_edit::meanwhile` | `go_on_doc` with the steps that they chose |
| **Two versions wait** | That they do. Deciding is for the desktop in 2.0. For another app: `Drive::read_both` and the version that both come from, then `aulora_client_edit::compare` | `Drive::decide` |
| **They link a file with Google Drive** | `Google::terms` in full, and `link::depth` of `Google::history`: how many versions there are, and how many more Aulora can keep. `Drive::ask_terms` asks for both | `link_pick` |
| **A link has stopped** | The reasons in `DriveLink`, and `link::offers` | `decide_link` |
| **They end a link** | Only if `link::ends` gives something: a button `link::END`, and then all of `Ends::text` with its two buttons. Ask `Drive::look_at_link` when it opens, and draw it again when `Say::File` comes. If the server refuses, more is open by now: leave it on screen | `decide_link` with `Ends::step` of what is on screen. Afterwards say `link::HAS_ENDED` |
| **Their words can't be saved any more** (`Drive::rescued`) | The words, on the first page, with a way to copy them | `take_rescued` |
| **The device can't write** (`Drive::is_unkept`) | That nothing is sent until it can | Nothing. It is tried again |
| **They disconnect Google** | `Google::affected` | `disconnect` |

**One question, not two.** Messages always get a cleaned file, and somebody is asked only if that didn't work. In Drive
people keep their own files as they are, so there the original goes up, and the question is `Telling`. Don't clean a file
before it is asked.

**A new version** names the version that somebody saw when they wanted it: `Drive::replace` takes it. Remember it before
the picker opens. If others were faster, both versions wait.

## Google

- **A document as a whole.** `Drive::show_all` has Google write all of it the way it writes a copy, to look at only. It is
  in `Doc::overview`, and `is_overview_old` says when the document has changed since. The tabs and cells that can be
  changed stay in `Doc::content`.
- **Nobody loads Google's script.** The picker is a page of Google's in the browser. `connections::path::START` with
  `Service::GoogleDrive` gives its address, also for picking more, and `Return` says where the browser comes back to.
  Then `Collect` and `Activate`, as in [the contract](../api/src/connections.rs). Afterwards ask `GetPicked`. A pick is good for a day.
- **How a link stands** (`GetLink`) has no stream. Ask when the file is opened, at each event of `file:<id>`, after one's
  own decision, and at `file_notice` on `user:<id>` if its `file` is the open one. Not by the clock.
- **Notices** have one source, `files.notices`, and [`aulora-notices`](../notices/README.md) puts them into the general
  list too. Show them as news only there. A list on the page for Google is the same ones to look up, without a badge.
- A picked file is copied to **My files** and never straight into a channel, because nobody has looked at it yet.

## A name for a link

A card with a link knows only the file's ID. `Drive::need` asks for it, and `Drive::referred` says what it is called, or
that it is gone. Someone who may not see the file learns no more than that.

## In which order

1. Lists, search, and opening text, tables, documents, pictures and pages.
2. Adding, new versions and saving to the device, with the question about the place.
3. Rename, move, share, delete, bring back, versions.
4. Google: the picker, the person's own documents, how links stand, notices.
