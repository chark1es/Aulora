# Rules for changing files

What every client has to decide in the same way when somebody changes a file: the desktop now, and the browser later.
Functions and small state over [`documents`](../api/src/documents.rs) of `aulora-api`: no view, no network, no clock.
What isn't saved yet, and when others were faster, is in [`aulora-client-files`](../client-files/README.md#an-editor).

**Owner:** the files worker.

| Module | What it decides |
| --- | --- |
| [`look`](src/look.rs) | What a file holds as lines and tables, and which step a change of a line, a cell or a text is |
| [`find`](src/find.rs) | Where words are in a text, in lines and in cells, and how far somebody is among them |
| [`compare`](src/compare.rs) | Two versions side by side: where they differ, who has changed it since the version that both come from, and the steps that make one of both |
| [`meanwhile`](src/meanwhile.rs) | What somebody typed into a Google document while others were faster, beside how it reads now, and the steps for what they choose |
| [`same`](src/same.rs) | Whether a Google document that was read again is the old one with what this person has saved, and nothing else |
| [`grid`](src/grid.rs) | Where the rows and columns of a table are: sizes, hidden ones, those that stay in sight, cells shown as one, and where scrolling and the keyboard lead |
| [`canvas`](src/canvas.rs) | The shapes of a slide: which one is under the pointer, how it moves, grows, turns and is painted, by the pointer or the keyboard, and what to say about it |
| [`dates`](src/dates.rs) | Which numbers of a workbook are a day or a time, by the format of their cell, and how they are shown |
| [`numbers`](src/numbers.rs) | How the format of a cell shows a number: decimals, thousands, percent and currency |
| [`cells`](src/cells.rs) | Several cells at once: number formats, colours, sizes, widths and heights, showing them as one, and what would go by that |
| [`typed`](src/typed.rs) | What a text that somebody types into a cell means: a number, a percentage, money, a day, a time, or only a text |
| [`region`](src/region.rs) | How people write numbers and days where the device is |
| [`format`](src/format.rs) | How a line looks, or a part of it, or a cell: bold and the like, colours, sizes, links, headings, lists, and which side it is on |
| [`marks`](src/marks.rs) | Highlights, comments and drawings in a PDF: from a place on the shown page to that in the file and back, for all four turns, and the list of comments |
| [`picture`](src/picture.rs) | Turning a picture and keeping a part of it, and what to say before that is saved |
| [`read`](src/read.rs) | The server's answer as a document, for a client that only shows it and has to be small, such as the browser. What only an editor needs stays empty |
| [`structure`](src/structure.rs) | Paragraphs, rows, columns, slides and sheets: what can be added, moved and deleted where somebody is |
| [`told`](src/told.rs) | What somebody did, in words, and whether it can be done to a newer version |

## What is typed into a cell

A text that looks like a number and stays a text makes sums wrong, and nobody notices. A text that was none and becomes a
number loses what it was. So a cell takes something for a number, money, a day or a time only if there is one way to read it:

- **Where the region decides, it has to be known.** `1,234` is 1234 in the United States and 1.234 in Germany, and
  `03/04/2026` is a day in March or in April. Without a region both stay text. `1,234.50` and `31/05/2026` need none.
- **These stay text:** noughts in front, whole numbers with more than eleven digits, digits in threes that could be a
  telephone number, and days before March 1900.
- **A cell that is formatted as text takes everything as text,** and so does any other with `'` in front.
- **The screen says what a text has become,** with a button that keeps the text. The cell gets a format that shows it.
- **An amount keeps its money.** `€20` typed into a cell that shows dollars gives it a format for euros. The cell's own
  format stays if the part of it that shows this amount has the same money, in whatever way. A format can have another
  part for amounts below nought.
- **A number says by which format it was read.** `20` is something else in a cell for dollars, for percentages and for
  days. If others have given the cell another format meanwhile, the server doesn't take the number.
- **A cell that isn't there has the format of its row or its column** (`Workbook::lines`), as in Excel. `5` in a column of
  percentages is 5% also in a cell that nobody has filled yet.
- **A percent sign counts only where it means that.** `25` is 25% in a cell with the format `0%`, and stays 25 with
  `0"%"`, where the sign is only a word. Each part of a format says it for the numbers that it shows.
- **Two versions of a workbook are compared by the number and by what it is of.** If one has another amount and the other
  another currency, somebody has to choose, and sees both with their money.
- **Whatever has more than a hundred bytes is a text** and isn't looked at any further, so a whole report can be pasted.
- **The field shows words that are read as the same thing again,** so that changing nothing changes nothing. A cell with
  several lines has a field with several lines, and every break stays as the file has it.

Formulas are written as Excel keeps them: with a point in numbers, and commas between the arguments.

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

## One version of two

`Comparison::new` takes both versions as wholes, and the one that both come from, `Compared::base`. Without that one
nobody can say who has changed something, so every place needs a choice.

1. Begin with `first_picks`. A change that only one side has made is chosen, so whoever just saves loses nobody's work.
   Where both have changed the same, somebody has to say. So they do for a formula that would meet changes of the other
   version, and for a text with parts that look different, which another text would drop. `warning` says so. The server
   looks at each formula of such a version once more, and refuses it if one that comes along would find anything else than
   in its own version. It also refuses changes to a sheet that has other rows or columns in each version. Show what it
   says, and keep the choices.
2. Read out `spoken` for the change that somebody is at. It has the number, the place, who has changed it, both sides
   and the choice.
3. `decision` is what to send, or what is missing. If all is taken from one side, that very version is kept, with
   everything that isn't compared. Otherwise it is `Decision::Edited`: the server puts the steps over one side. It begins
   with the side that needs no more steps than the server makes, which are a hundred.
4. Name exactly the two versions that were compared. If either has moved on, the server changes nothing. Compare the
   newest ones then, and `carry` the choices over: they stay for the same place, if both sides still hold the same
   there. A cell is known by its name. Where it isn't certain that a line is the same one, the choice begins anew.

## What was typed while others were faster

A Google document has no versions here, but each step names the words that it was made for. `Meanwhile::new` takes the
steps that weren't saved and the document as it is now. Read that after the saving stopped: `Doc::is_beside` says when.

1. Begin with `first_picks`. What nobody else has touched in a paragraph is chosen, if that still stands at its place and
   nothing else looks like it. Where others have changed the same words, somebody has to say. **The same words elsewhere can
   be another paragraph, or another box of a slide.** So up to four places are offered then, each with what stands before it,
   and none is chosen. That it says so elsewhere already never counts as done. Letters of several looks aren't replaced
   without a word either. What only others have changed is no choice and always stays. A number whose cell shows numbers in another way by now brings the format along that it
   was typed in.
   **No cell is chosen by itself**, also if it reads as before: after a new row the same name is another cell, and a
   formula reads others. `is_as_before` says for which ones a client can offer one button. A text with
   several looks isn't one of them: whatever is typed over it has one. After `Stop::Unsure`, call
   `doubt_all`: what was typed can have arrived, and somebody can have taken it back.
2. Read out `spoken`, and mark what `marks` says in both texts.
3. Show `there`, which is in the document already, and `rest`, which has no place any more. Offer to copy the rest: it is
   gone once somebody goes on.
4. Give `steps` to `Drive::go_on_doc`. It names a formula for a cell that isn't on screen as missing, too, and
   the same number there: it can be shown in another currency by now. If somebody
   is faster once more, nothing is saved and it all comes back.
5. If other cells of the same revision are here, make a new one, `recall` the old one and `carry` the choices over. So
   a choice for a cell stays when somebody scrolls away from it. Of a newer revision, only `carry` them over, and then
   call `ask_again`: whoever took theirs for a cell has to look once more.
