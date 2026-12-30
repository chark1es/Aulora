# The shared notes of a workspace

`aulora-notebook` keeps the notes of one account: the library with its folders and tags, open notes, what someone
writes while others write too, the history, and the search. The desktop, iPhone and Android apps share it. It has
no thread, clock, network, file or view. The rules for a single note are in
[`aulora-client-notes`](../client-notes/README.md).

**Owner:** the documents worker.

| Part | What it does |
| --- | --- |
| [`Runner`](src/runner.rs) | The notebook together with `Accounts`. An app talks to this one |
| [`Notebook`](src/notebook.rs) | Decides everything. One for each account, and all views share it |
| [`Page`](src/page.rs) | One note: its text, what someone wrote, and whether that is saved |
| [`History`](src/history.rs) | Earlier versions, compared with the one before or with the note now |
| [`Search`](src/search.rs) | Hits from the server, and from titles and first lines until it answers |
| [`Keeper`](src/keeper.rs) | What the device keeps, in the store's thread |
| [`words`](src/words.rs) | What to say about all of this, as the web client does, and the names of the orders for `sort_by` |

## Use it

An app has one `Runner` for each account, where its `Accounts` is, and one `Keeper` beside that account's store.
Each call of `Runner` returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `jobs` go to `Keeper::run`, in the store's thread and in their order. What that returns goes to `Runner::back`.
3. `says` is for the views, in order. `Say::Library` and `Say::Note` say what to draw again.
4. `wake` says when to call `Runner::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` on to `Runner::told`. Views read from `Runner::book`,
and do something with `Runner::with`:

```rust,ignore
let ((), step) = runner.with(accounts, now, |book, now| ((), book.typed_body(&note, text, now)));
let (act, step) = runner.with(accounts, now, |book, now| book.file(&note, Some(folder), now));
```

| A view that | reads | and calls |
| --- | --- | --- |
| shows the library | `state`, `age`, `is_whole`, `trouble`, `places`, `list`, `order`, `version` | `act` with any command but `UpdateNote`, `file`, `tag`, `sort_by` |
| shows a note | `page`: `title`, `body`, `note`, `version`, `is_gone`, `problem`; `is_behind` | `open`, `close`, `tick_box` |
| lets someone write | `saving` with `words::saving`, `Page::conflict`, `may` | `begin_writing`, `typed_title`, `typed_body`, `save`, `end_writing`, `discard`, `keep_mine`, `take_theirs`, `as_new` |
| shows the history | `Page::history` with `entries`, `compared`, `problem` | `look_back`, `compare`, `stop_comparing`, `restore`, `look_away` |
| searches | `search` with `hits` and `words::found` | `look_for`, `look_further` |

- **A start looks only into the store of the device.** What isn't saved there is asked for and sent, and nothing
  else. Call `open_library` when somebody opens Notes, or when something needs the titles. Opening a note and
  searching do it by themselves.
- **`sort_by`** changes the order of every `list`: last changed, last made, or by title. The device remembers it, and
  forgets it with the notes when access ends.
- **`composes`** says that the keyboard is in the middle of a word, as with Japanese and Chinese. Nobody else gets half
  a word then: it is saved once the word is done, and until then it is a draft on this device. After 30 seconds without
  a letter (`COMPOSING_MS`) it is saved all the same. Android's keyboards compose every word, also in English, and don't
  end the last one, which would never be saved otherwise. Nobody takes that long to choose a sign. Leaving the note, being
  done with it (`end_writing`) and closing the app (`pause`) end the word at once, so nothing waits then. A view can also keep such a text to itself, and hand it over once the
  word is done. If somebody else has written over the same place by then, hand both over with `typed_apart`, and the
  person chooses.
- **`open` and `close`** are for each view that shows a note. The last `close` saves at once.
- **A field takes the text over** when `Page::version` is another one than before. Typing changes it too, for the
  other views of the same note. The field that someone types in has that text already: remember the new version right
  after `typed_title` and `typed_body`, so that its caret stays where it is. Only if the page then has another text than
  that, take it over: whoever goes back to what they began from sees what others wrote since.
- **The buttons for Markdown** are `mark` in `aulora-client-notes`, and `parse` in `aulora-client-chat` reads a text
  for display.
- **Before the app goes out of sight**, call `pause`, and wait for `Say::Rested`. By then the device has what isn't
  saved, and has deleted what somebody took back.
- **Ask first** before `discard`, `take_theirs`, `keep_this`, `take_earlier`, `restore` and anything that deletes. Take
  what the person sees when the question appears, and hand it over with the yes: `Page::seen` for texts that aren't
  saved, and else the revision, also for `DeleteNote`, `DeleteFolder` and `DeleteTag`. If it is something else by then,
  nothing happens, and they hear that they have to look again.
- **The history** is there for as long as a view shows it. Each one calls `look_back` once and `look_away` once, and
  `look_again` to load what couldn't be loaded.

## What it holds to

- **Nothing that was typed is lost.** It is a draft on this device within about a second, until the server has it.
  After a restart `unsaved` lists every note with one, open or not, and it is saved with the next connection. If the
  device can't keep it, `Saving::Unkept` says so.
- **A draft that can't be read is no missing draft.** Nothing is written over it, it is read again, and it is put
  together with what was typed since. If the two exclude each other, both stay, also over another start, and nothing
  is sent before the person has chosen: `has_earlier`, `keep_this`, `take_earlier`. Until then `knows_unsaved` is false, and `trouble` says so if it lasts.
- **What somebody took back isn't saved.** Its draft is deleted. If the device can't do that, it tries again,
  `Saving::Undeleted` says so, and `has_undeleted` is a reason to ask before the app ends.
- **One save at a time for each note.** If somebody was faster, their change to another part is taken in. If it was
  the same part, nothing is sent until the person has decided.
- **Everything but writing needs a connection**, and says so without one. A new note does too.
- **Old content says how old it is.** `age` is `Now` only while the server has said that nothing is missing.
- **When access ends, everything goes at once**, from the views and from the device. `Say::Rescue` hands back the
  lines that this person wrote, once, and nothing of anyone else's.
- **When access is back, so are the notes on screen**, with their history. The library is asked for when the rights or
  the workspace say so, and by itself with longer and longer pauses, because its end can come after that.
- **A deleted note keeps what someone was writing in it** until they copy it, make a new note of it, or discard it.

## What the server doesn't have

There are no favourites and no sharing of single notes in the API. Everyone who may see notes sees all of them:
`words::READERS` says that.

## Limits

The device keeps the texts of the 100 notes that were read last, and what isn't saved up to 1 MiB for each note.
Collections 24 to 28 of the store are the ones used here.

## How long a letter takes

In a note of 500 paragraphs, over 200 letters, on 28 December 2026 (commit `a4950d80`):

| | Median | 95th percentile | Worst |
| --- | ---: | ---: | ---: |
| Desktop, with a screen reader | 9.3 ms | 9.9 ms | 16.5 ms |
| Desktop, without one | 1.6 ms | 2.7 ms | 6.9 ms |
| Phones, shared part, a letter | 1.1 ms | 1.2 ms | 1.3 ms |
| Phones, shared part, a pause in typing | 3.0 ms | 3.1 ms | 3.1 ms |

One frame has 16.7 ms. After a pause, the text is kept and the whole note is read again. This was a machine of GitHub's
with an AMD EPYC 9V74. Others gave the desktop with a screen reader from 8.2 to 12.6 ms in the 95th percentile. A phone is
several times slower, and its own field and lists come on top. The workflow `rust-typing.yml` measures again, by hand.

**On Android 36, in GitHub's emulator** ([run 52352334029](https://github.com/chark1es/Aulora/actions/runs/52352334029)),
as averages for one letter:

| | A few words | 500 paragraphs |
| --- | ---: | ---: |
| What the app does | 1.7 ms | 3.3 ms |
| Android's layout | 1.6 ms | 1.6 ms |
| Recording what is to be drawn | 0.9 ms | 1.5 ms |
| Drawing it, without a graphics chip | 229 ms | 200 ms |

The first three come to 4.2 and 6.4 ms of the 16.7. The last one says only that this emulator has no graphics chip: how
long the drawing takes, and so whether a letter keeps to one frame, can only be measured on a real phone. The app's own
field on the iPhone isn't measured again yet.
