# Board, notes and files on the web: plan

Written 28 December 2026, against `rust/web-split` and the server on `rust/server-packages` (#222).
What is built is described in [the web client](../../rust/web/README.md).
Where this disagrees with [the architecture](architecture.md), the architecture wins. Calls and meetings have a
plan of their own.

## What is downloaded, and when

Everything here is loaded after the first screen, by the way that the client's split has: when it is opened, or in
the background three seconds after someone is connected. If a part can't be loaded, its page says so and offers
another try. **The first screen gets only the tile in the rail,** and stays under 550 kB.

| Part | What is in it | Limit, Brotli |
| --- | --- | --- |
| `board` | Boards, cards, search, settings of a board | 60 kB |
| `notes` | Library, reading, search | 50 kB |
| `notes_edit` | Editor, history, comparing two versions | 40 kB |
| `files` | Browser, uploads, history, conflicts, pictures | 60 kB |
| `files_text` | Text, code and the grid for CSV, to read | 30 kB |
| `files_office` | Word, Excel and PowerPoint, to read | 60 kB |

The limits are guesses. For comparison: administration adds 39 kB to one file, and people, settings, invites and
recovery together 41 kB. After the first build of each part, its limit goes down to what it needs, with little
room. The parts share the [Markdown](#shared-rules) and the upload code. The splitter puts that into a shared file,
which gets a line of its own in `budget.mjs`.

## Shared rules

Rules without views, network or clock, for every client, in the way that `client-chat` has them:

| Crate | What |
| --- | --- |
| `crates/client-board` | What an event changes on a board, a move before the server has answered it and when it is taken back, filters, what two editors of a card changed |
| `crates/client-notes` | The tree of folders, the views of the library, saving with a revision, comparing two texts by lines |
| `crates/client-files` | An upload in parts with its pauses, a save that is sent again under the same ID, what each format offers, joining a view's parts |
| `crates/client-chat` | `document` reads a longer text: headings, lists, checklists, quotes and code, by the rules of 1.x. Notes and cards use it. It returns data and never HTML |

**A named link keeps its address in sight, in every client.** `[map](https://a.example)` reads as
`map (https://a.example)`, because a name that hides where it leads is a gift for phishing. `document` does this, so no
client may draw such a link in another way.

The old crates `aulora-board` and `aulora-notes` hold sample data for the desktop shell. They aren't used here.

## Board

Routes: `/board`, `/board/<id>`, `/board/<id>/card/<card>`. They exist.

**1. Boards.** Those that one may open, private ones with a mark, archived ones on request. New, rename, share,
archive, delete, as far as the rights allow.

**2. One board.** Columns side by side, on a phone one at a time. Up to 500 cards: a column draws only what is near
its viewport. A card shows title, labels, people, priority, dates, checklist, files, links and a running timer.
Filters by text, people, labels and priority narrow the cards that are here.

**3. Moving a card.** By dragging with a mouse or a finger, and by a menu and keys, which do the same: column, up,
down, to the top, to the end. The card moves at once and goes back if the server refuses. A move names the card that
it goes in front of, so two people can move at the same time. A full column says so before the drop.

**4. A card.** Over the board on wide pages, and a page of its own on narrow ones. Title, description, checklist,
people, labels, dates, estimate, links, files, comments, activity, timer. Each field is saved on its own with the
revision that it began from.

**5. Two editors.** On a conflict nothing is lost: what was typed stays, the other's text stands beside it, and one
chooses. Fields that only one of the two changed are joined without a question.

**6. Search** over all boards. A page can be empty and still have more: it says so and offers to go on.

## Notes

Routes: `/notes`, `/notes/<id>`, `/notes/<id>/history`. They exist.

**1. Library.** Folders, tags, unfiled, archived, and everything, as views of one list of up to 2,000 notes. New,
rename, move and delete folders and tags. Moving works by dragging and by a menu.

**2. Reading.** The note as text on paper. Links open only after a click. Pictures from elsewhere aren't loaded:
the policy forbids it, and a link stands in their place. Checklists can be ticked while reading, if one may edit.

**3. Editing.** The Markdown source in the browser's own text field, with buttons and keys for the usual marks, and
a preview beside it on wide pages. That keeps input methods, spelling, undo and screen readers working, as the
composer does. 1.x worked in the same way.

**4. Saving.** By itself, a moment after typing stops, and with a key. The state is always on screen: saved, saving,
not saved and why. What isn't confirmed is a draft in the encrypted store, and survives closing the tab.

**5. Conflict and history.** The same view compares two texts by lines: mine and theirs, or two revisions. One can
take either, or go on writing with both on screen. Any of the last 100 revisions can be read and brought back.

**6. Search.** The server looks at 300 notes for each page. While there are more, the page says that older notes
haven't been searched, and offers to go on.

## Files

Routes: `/drive`, `/drive/<id>`. History, conflicts and a channel's files need routes too, as on the desktop.

**1. Browser.** Mine, recent, each channel, deleted. Name, who saved it when, size, and marks for a conflict, a
stopped Drive link and lost content. Rename, move, share, delete and bring back, if `can_manage` says so.

**2. Uploads.** By a button, by dropping, by pasting. In parts of 4 MiB with progress, and they can be cancelled.
After an interruption they go on, also after a reload if the same file is chosen again: a page can't keep a file by
itself. Leaving the page during an upload asks first.

**3. One file.** Saving the original to disk always works. Beside that:

| Format | Shown |
| --- | --- |
| Picture | Zoom, fit, 100 % |
| Text, Markdown, code | Lines, only those in view, and find |
| CSV | A grid that draws only what is in view |
| Word, Excel, PowerPoint | From `files.view`, with the notice that it can look different elsewhere |
| PDF | Name, history and saving to disk at first. Pages follow: see below |

A new version of any format can be uploaded over the old one. Changing a file in the browser comes after 2.0, as the
[release matrix](feature-audit.md#platform-release-matrix) has it.

**Pages.** The server draws the pages of a PDF, in a process of its own (`rust/page-previews`). `GetPages` gives their
sizes and an address, and `{url}/{page}/{width}` is one picture. The address ends after five minutes. `GetPageText` gives
the text with a box for each letter, for selecting, searching and screen readers. The viewer asks for what is in view, in
the width that it has, and draws the space of the others from their sizes. An operator can turn this off. Then the page
says why, and offers history and saving to disk.

One viewer serves files and attachments, on messages and on cards: `PageSource` says which of the two it is. An
attachment that isn't a PDF or is too large is refused, and then it can be saved to disk. If `PageText.missing` is
true, the page says that some characters can't be shown (`client_files::pages::MISSING`).

**4. History and conflicts.** Versions, latest first. Any that is kept can be opened, saved to disk, or made the
current one again. A conflict shows both versions with author and time, and points to the desktop app, which
resolves it.

**The place of a photo.** `client-clean` takes the place and other traces out of pictures, films and voices, in pieces, so
a large film is never in memory. On messages and cards that always happens. If a file can't be cleaned for sure, the
person decides. "My files" keep the original. When a file is added where others can open it, or a new version goes over
such a file, one question comes for all files that were picked together, and only if one of them says something. When a
file that is already here is moved or shared, the server looks at it and at its older versions (`GetTells`), and can
share a clean copy (`CopyClean`). The original stays as it is, and the words say that there are two files then. That
comes with server round 6.

**5. Chat and cards** use the same uploads and the same viewer for pictures. With that, the client's oldest known gap
closes: attachments in messages show only as a number today.

**6. Drive.** Status of a link, its reasons and notices, and disconnecting. What needs a decision points to the
desktop app. Picking a file is required too, but Google's picker is a script that our policy doesn't allow. It needs
a page of its own, as the GitHub App's form has.

**7. Writing on while a file is on its way.** In the first version a message stays in its field until its files have
arrived, and holds up the next one. Before 2.0, after the files pages, it goes into the list at once with its own
files, their progress and a question if there is one, and later messages go ahead of it, as in the other apps. A
reload still loses what hasn't been uploaded, and the browser asks before that.

## Emojis

`client-emoji` (#248) has the list, the search, skin tones, `:codes:` and what someone used last. The web draws it:

- The picker, the names and the suggestions for codes are a part of their own. It is loaded when somebody opens the
  picker or begins a code. The menu of a message keeps six, which need no list.
- It replaces the 24 emojis in `features/chat/src/actions.rs`. Both of its notices have to be shown in the client.
- What this browser can't draw is left out of the picker, and never out of the reactions of others.

## Rules for all of them

- **Nothing typed gets lost.** It is a draft in the encrypted store until the server has confirmed it, under the same
  rules as a message: gone after signing out, and gone when access is lost.
- **Losing access closes the content at once,** in every tab, and deletes its drafts.
- **A repeated save has the same ID,** so it is applied once.
- **What the server calls `damaged` or `lost`** is shown as that, and can't be edited.
- **Everything that works by dragging works by keys and by a menu.** A screen reader hears where a card went.
- **Nothing in a file runs.** Content is shown as text or as our own drawing, never as HTML from a file. Pictures are
  shown from a `blob:` address, SVG only as text.
- Large lists and grids tell readers their size and position, as the timeline does.
- Diagnostics get no names and no content.

## Order of work

1. **Markdown blocks** in `client-chat`, first, because cards and notes need them.
2. **Board:** rules, then boards and one board to read, moving, the card with its two editors, search and settings.
3. **Notes:** rules and library, reading, editing with drafts, conflict and history, search.
4. **Uploads,** and with them attachments in messages, on cards and in profiles.
5. **Files:** `client-files`, browser, pictures, text and CSV, history, state of conflicts.
6. **Office files to read,** then Drive, then PDF pages.

Each step is one PR with tests with the real server in all three browsers: refusal, retry, two tabs, two people at
the same time, a reload in the middle, access lost in the middle, only the keyboard, and phone size. The board is
measured with 500 cards, the library with 2,000 notes, and the grid with 100,000 rows.

**Only real devices show:** dragging with a finger while the page scrolls, input methods in the editor, the file
dialogs of phones, and screen readers in the board.

## Missing outside the client

- **Large notes.** A note has up to 100,000 characters, which can be more than the 256 KiB that a command may have.
  The server allows it for commands with the mark `Command::LARGE` (#226). `api-client` has to follow the mark, or long
  notes can't be saved.
- **Routes** for a channel's files, history and conflicts, in `api-client`, together with the desktop.
- Nothing for the content of files: the server sends it with a policy of its own (`default-src 'none'; sandbox`),
  `nosniff` and, unless it is a picture or the like, as a download. The page's policy allows pictures from the server
  and from `blob:`.

## Decided on 28 December 2026

1. **PDF:** no PDFium and no `pdf.js` in the browser. History and saving to disk come first, then pages that the server
   draws.
2. **Word, Excel and PowerPoint:** to read, with history and new versions by upload. Editing them, cropping pictures
   and editing text files come after 2.0.
3. **`client-files`** is written here first, without anything of a browser in it. The rules come from the plan of the
   desktop's files screens. The desktop and Android build on it later.
