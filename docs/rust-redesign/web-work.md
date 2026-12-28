# Board, notes and files on the web: plan

Written 28 December 2026, against `rust/web-split` and the server on `rust/server-packages` (#222). No code yet.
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
| `files_text` | Text, code and the grid for CSV, to read and to edit | 40 kB |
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
| `crates/client-chat` | Its `markup` gets blocks: headings, lists, checklists, quotes, code, tables. Notes and cards use them. It still returns data and never HTML |

The desktop plan begins with "model and transfers, without views". That is `client-files`, so one of us writes it and
the other uses it.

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

| Format | Shown | Changed |
| --- | --- | --- |
| Picture | Zoom, fit, 100 % | Turn and crop |
| Text, Markdown, code | Lines, only those in view | Typing, find |
| CSV | A grid that draws only what is in view | Cells, rows, columns |
| Word, Excel, PowerPoint | From `files.view`, with the notice that it can look different elsewhere | Not in the first version: see below |
| PDF | See below | Not in the first version |

A new version of any format can be uploaded over the old one.

**4. History and conflicts** as in the desktop plan, with the same choices.

**5. Chat and cards** use the same uploads and the same viewer for pictures. With that, the client's oldest known gap
closes: attachments in messages show only as a number today.

**6. Drive.** Status of a link, the steps that it needs, and disconnecting. Linking a new file waits for Google's
picker, whose script our policy doesn't allow. It needs a page of its own, as the GitHub App's form has.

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
5. **Files:** browser, pictures, text and CSV, history and conflicts.
6. **Office files to read,** then Drive.

Each step is one PR with tests with the real server in all three browsers: refusal, retry, two tabs, two people at
the same time, a reload in the middle, access lost in the middle, only the keyboard, and phone size. The board is
measured with 500 cards, the library with 2,000 notes, and the grid with 100,000 rows.

**Only real devices show:** dragging with a finger while the page scrolls, input methods in the editor, the file
dialogs of phones, and screen readers in the board.

## Missing outside the client

- **Large notes.** A note has up to 100,000 characters, which can be more than the 256 KiB that a command may have.
  The server allows it for marked commands. `api-client` has to know the mark, or long notes can't be saved.
- **Routes** for a channel's files, history and conflicts, in `api-client`, together with the desktop.
- **Drafts of a whole note.** `rust/desktop-account` lets a draft hold a whole document (`5db7bec3`). Notes need that.
- Nothing for the content of files: the server sends it with a policy of its own (`default-src 'none'; sandbox`),
  `nosniff` and, unless it is a picture or the like, as a download. The page's policy allows pictures from the server
  and from `blob:`.

## To decide

1. **PDF.** Drawing pages needs PDFium or `pdf.js`, both far larger than any part here. The browser's own viewer can't
   be used from the server's address, because a file is sent with `sandbox`. I'd begin with name, history and saving to
   disk, and try in step 5 whether the viewer takes a `blob:` address in all three browsers. Marks stay with the
   desktop at first.
2. **Editing Word, Excel and PowerPoint on the web.** The server can do it, and the desktop gets it. I'd leave it out
   of the first version, because every format is an editor of its own. A new version can be uploaded.
3. **Who writes `client-files`:** the desktop worker or I?
