# Rules for changing files

What every client has to decide in the same way when somebody changes a file: the desktop now, and the browser later.
Functions and small state over [`documents`](../api/src/documents.rs) of `aulora-api`: no view, no network, no clock.
What isn't saved yet, and when others were faster, is in [`aulora-client-files`](../client-files/README.md#an-editor).

**Owner:** the files worker.

| Module | What it decides |
| --- | --- |
| [`look`](src/look.rs) | What a file holds as lines and tables, and which step a change of a line, a cell or a text is |
| [`find`](src/find.rs) | Where words are in a text, in lines and in cells, and how far somebody is among them |
| [`grid`](src/grid.rs) | Where the rows and columns of a table are: sizes, hidden ones, those that stay in sight, cells shown as one, and where scrolling and the keyboard lead |
| [`canvas`](src/canvas.rs) | The shapes of a slide: which one is under the pointer, how it moves, grows, turns and is painted, by the pointer or the keyboard, and what to say about it |
| [`dates`](src/dates.rs) | Which numbers of a workbook are a day or a time, by the format of their cell, and how they are shown |
| [`numbers`](src/numbers.rs) | How the format of a cell shows a number: decimals, thousands, percent and currency |
| [`cells`](src/cells.rs) | Several cells at once: number formats, colours, sizes, widths and heights, showing them as one, and what would go by that |
| [`format`](src/format.rs) | How a line looks, or a part of it, or a cell: bold and the like, colours, sizes, links, headings, lists, and which side it is on |
| [`marks`](src/marks.rs) | Highlights, comments and drawings in a PDF: from a place on the shown page to that in the file and back, for all four turns, and the list of comments |
| [`picture`](src/picture.rs) | Turning a picture and keeping a part of it, and what to say before that is saved |
| [`structure`](src/structure.rs) | Paragraphs, rows, columns, slides and sheets: what can be added, moved and deleted where somebody is |
| [`told`](src/told.rs) | What somebody did, in words, and whether it can be done to a newer version |

## Nothing is lost silently

1. **Name the version on screen** with each edit, and not the newest one that you have heard of. Places count from it.
   The server then finds the same places in a newer version, or says that they don't fit.
2. If it says so, show the file as it is now, and beside it every step with `told::did`. That names also what has no
   words, such as a turned picture or a deleted row.
3. Offer to do it again only if `told::fits_anywhere`, to save it beside the newer version, and to drop it. Nothing is
   chosen beforehand.
4. A step that moves the places of others, such as a new row, goes alone: `structure::waits` says when it can't go yet.
   Offer it only on the newest version, and show the version that it made before anything else is changed.

**A turned or cut picture** makes one version, however often somebody turned it. Say `picture::EARLIER` before they save:
what they cut away can still be seen in the history by whoever can open the file.
