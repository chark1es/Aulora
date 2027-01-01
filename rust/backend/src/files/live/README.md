# Google documents, edited where they are

A person edits a Google Doc, Sheet or presentation in Aulora, in their own name and with their own rights at
Google. Nothing is converted and nobody else gets access by it.

| File | What is in it |
| --- | --- |
| [`mod.rs`](mod.rs) | What all kinds share: who may, how often, and one edit after another |
| [`journal.rs`](journal.rs) | What was sent and what came of it |
| [`docs.rs`](docs.rs) | Docs: reading, and an edit from the request to its answer |
| [`doc.rs`](doc.rs) | Docs: what Google sends, as a tree with sizes, and as the model of a Word file |
| [`plan.rs`](plan.rs) | Docs: steps of an edit as Google's requests |
| [`fit.rs`](fit.rs) | Docs: the places of an edit in a newer document, and the look at the result |
| [`sheets.rs`](sheets.rs) | Sheets: reading, and an edit with a look before and after it |
| [`grid.rs`](grid.rs) | Sheets: what Google sends, a window at a time, and as the model of a workbook |
| [`cells.rs`](cells.rs) | Sheets: steps of an edit as Google's requests |
| [`slides.rs`](slides.rs) | Slides: reading, an edit from the request to its answer, and its place in a newer version |
| [`deck.rs`](deck.rs) | Slides: what Google sends, and as the model of a PowerPoint file |
| [`shapes.rs`](shapes.rs) | Slides: steps of an edit as Google's requests |
| [`proof.rs`](proof.rs) | From where the next edit goes on. It is decided only there, for all kinds |
| [`whole.rs`](whole.rs) | Whether a slide, a paragraph or a tab is still the same, also in what isn't shown here |

## What is removed was seen

**Whatever an edit removes has to be what the person saw, all of it.** If that can't be shown, nothing is done and
the answer is `Moved` with the reason.

| Removed | What has to be the same |
| --- | --- |
| Paragraph, row or column of a table, tab in a Doc | Everything that Google says of it: text, looks, pictures. Google would put a deletion together with what others write at the same time, so it goes only to the very revision that it was planned on |
| Rows or columns of a sheet | Each cell's value, look, note, rule and link. If the person hasn't had all of them on their screen, nobody may have changed the spreadsheet since |
| A sheet | What the person saw of it, and nobody may have changed the spreadsheet since: charts and rules go too, and aren't shown here |
| A slide | Everything that Google says of it, with the speaker's notes, tables and pictures |

**A sheet is known by Google's number, not by its name.** If somebody has given the name to another one, that one
isn't touched.

**What still can't be known:** Google's API says nothing of animations and transitions on a slide. Comments are kept
by Drive and stay. For a spreadsheet, the second between the last look and the edit stays, as described below.

## What waits behind a save

Somebody types on while a save is on its way, and that goes out with the revision in the save's answer. They have seen
nothing of what others did meanwhile. **So a revision only passes as theirs if it is proven that nothing but their own change
made it.** Any other one ends with a `+`, and clients give it back as it is.

| | Proven if | What goes on from a `+` |
| --- | --- | --- |
| Docs, Slides | Google was asked to take the edit for nothing but the revision that the person saw, and the document read after it has the revision that Google says it made | Nothing, until the document has been read again. The answer says `merged` |
| Sheets | Never: Google has no revisions there, and the time of the last change says nothing about who else was there | Plain values, looks and sizes, each only if its own place is as the person knows it: as they saw it, with what they have changed themselves. A formula and everything else that needs the very version is `Moved` |

If an answer of Google's was lost, or nobody could read the document after a save, nothing is proven either.

**Looks are compared by all that Google says of them,** also where only a part can be shown here: a colour of the theme, how
much shines through, dashes.

## One editor for Word files and Google Docs

`ReadGoogle` gives the same `Content::Word` as a view of a Word file, and `EditGoogle` takes the same
`WordEdit` steps. Only what a Word file doesn't have is extra: tabs, a list with boxes to tick, and the
revision, which is Google's text and not a number. A paragraph's style is Google's name, such as `HEADING_1`.

Google counts UTF-16 units over a whole tab, with one more for each table, row and cell. The wire counts
paragraphs and characters. The server keeps the tree, so clients never see Google's places. If the sizes in a
tab don't add up to what Google says, it can be read and not edited.

A link to a place in the document itself begins with `#` and has Google's name of that place. Nobody can open it here, but
whoever compares two readings sees that it leads to another heading.

## An edit of a Doc

1. The server plans it on the revision that the person saw. It remembers those for half an hour.
2. It is written to `google_edits`, and then sent with `requiredRevisionId`, so that Google takes it only if nobody
   has written since. If somebody has, new letters, paragraphs, tables, rows and columns are sent with
   `targetRevisionId`: Google puts them together with what others wrote, and says nothing of that. An edit that removes something, types over letters, joins two paragraphs, or sets a look or a link has
   `requiredRevisionId` instead, and Google refuses it if there is a newer one. Otherwise it would take away what
   somebody has just set there, and nobody would hear of it.
3. The document is read again and compared. `merged` says that others have written too. `review` lists each
   paragraph of the edit that reads differently than it should, so that the person can look.
4. If Google refuses the revision, the server finds the places in the newer document and sends the edit
   once more. If a place is gone or changed, or what the edit would replace isn't as the person saw it, nothing is
   done and the answer is `Moved`.

## Once, in a Doc

Google has no operation IDs. So every edit also leaves a **named range** in the document, in the same request:
all of it is made or nothing. Google's editor doesn't show named ranges, and other programs can see them. The
name is random to everybody else. The next edit of the same person takes the last one away, unless its answer
is still missing: then only the range can say whether that edit is in. It takes away what its own journal knows
as finished and nothing else, whatever a range is called. The journal forgets an edit after a month, so the last
range before a longer pause stays in the document.

| What happened | What the server does |
| --- | --- |
| Google said yes, and the client didn't hear it | Gives the stored answer again |
| Google's answer was lost | Looks for the range. If it is there, the edit is in |
| No range, and the document is unchanged two minutes later | It never arrived. Sent again |
| No range, and somebody has written since | **It can't be told.** `Unsure`, and nothing is sent by itself |
| Google refused it | Nothing was done. The next try starts fresh |

**What isn't certain:** a request that Google carries out more than two minutes after the connection broke would
be there twice. And somebody can remove the text that the range is on in the same two minutes: then an edit
that is in is reported as `Unsure`, never the other way round.

## Google Sheets

`ReadGoogle` takes a sheet's title and a range of at most 50,000 cells, and gives the same `Content::Workbook`
as a view of an Excel file. `EditGoogle` takes the same `SheetEdit` steps. Texts are written as they were typed:
`=1+1` and `2027-01-02` stay texts unless the client says that they are a formula or a number.

**Google has no revisions here.** Whoever writes last wins and nobody is told. So an edit goes like this:

1. The server reads what the person had on their screen once more. If a cell of the edit holds something else, or
   rows or columns have moved, nothing is written and the answer is `Moved`. The same goes for a look or a size that the
   edit replaces, and for a number if the cell shows numbers in another way by now. **Whatever isn't compared needs the
   very version that the person saw,** by the time of its last change: a formula, because it reads other cells, and
   everything about rows, columns, merged cells and sheets. After half an hour the server has forgotten the screen, and
   then any change of the spreadsheet counts. A new value takes away the looks that parts of a text have, so those have to
   be the ones that the person saw.
2. All steps go to Google in one request, which it carries out as a whole or not at all.
3. The cells are read back. `review` lists each that holds something else by now, with what the person typed, so
   that they can put it back, and the format that a number was meant in: 20 dollars aren't 20 euros. **The server never
   does that by itself.**

**What a column is called counts for a number far down in it too.** So the first ten rows are read and remembered with every
window that doesn't begin at the top. They also go to the client with it, as more cells of the same sheet. A client that
compares two readings by itself, before it tries a formula once more, sees in them that the column has another name.

**A format says how much a number is, and not only of what.** `"€"#,##0,` shows 20,000 euros as 20, so after a save that is
another format than `"€"0`. So is one with another limit, such as `[>999]`.

**What isn't certain:** if somebody writes into the same cell between steps 1 and 2, which are about a second
apart, their text is overwritten, and neither of them is told. Google keeps it in the version history. The same
goes for rows that somebody adds in that second: then the edit lands beside its place, and `review` shows it only for
cells that were set, not for formats.

Google's data doesn't show afterwards that this has happened. The last person who changed the file is then the one
whose edit overwrote the other's, the time is that edit's, and Drive's `version` rises by a number that nobody states,
also for changes that aren't in any cell. So there is no note after a save that could be wrong or missing. **The editor's
help says it once**, in these words: "If you and somebody in Google Sheets change the same cell within the same second,
only one of the two stays. The other is in Google's version history."

Every edit also creates **developer metadata** in the spreadsheet, in the same request, with a number that comes
from the save's ID. After a lost answer the server looks for that number: if it is there, the edit is in. If not, the
server waits until two minutes after the lost request, looks again, and only then sends the edit once more. Google
should refuse a number that is there already, which would also stop a request that arrives later still. Nothing here
depends on that alone. The metadata is visible only to the Google project of this server, and goes with the first edit
of the same person after ten minutes. A repeat that comes later than that, after somebody has written, is answered
with `Unsure`.

Not possible here: charts, filters, pivot tables, notes, comments, protected ranges, rules for formats, frozen
rows, and text with several looks in one cell. What is there stays as it is.

## Google Slides

`ReadGoogle` gives the same `Content::Deck` as a view of a PowerPoint file, and `EditGoogle` takes the same
`SlideEdit` steps: text and its looks, order of slides, new, copied and removed slides, places and paint of shapes.
Google names slides and shapes by texts that stay. The wire's numbers are places in the revision that was read, and
the server knows which name each one has. A shape inside a group says where it is on the slide. **So two readings on the
wire don't say whether a slide is still the same one,** nor whether a colour of the theme is: a client never goes on by
itself from a revision that isn't proven.

**An edit is made only to the revision that it was planned for** (`requiredRevisionId`), so nothing of anybody else's
is overwritten, not even within a second. If there is a newer one, the server finds the same slides, shapes and
paragraphs in it by their names and plans the edit there. If one of them is gone or reads differently, or if letters that
the edit replaces look different, nothing is done and the answer is `Moved`. A slide that somebody has changed isn't
removed. After three tries against others who keep writing it is `Moved` too.

**Once.** A request whose answer was lost can't get in any more as soon as there is another revision, and until then
it can be sent again without a danger: Google takes one of the two. If there is another revision, the server compares
what the edit was about with how it was before and how it should be:

| What it finds | What it does |
| --- | --- |
| Everything as it should be, or a new slide with a name of this edit | It is in |
| Everything as it was | It never got in, and is made anew in the newer revision |
| Neither, two minutes later | **It can't be told.** `Unsure`, and nothing is sent by itself |

**What isn't certain:** if somebody undoes an edit right after it got in and its answer was lost, it looks as if it
never got in, and is made again. Looks, such as bold or a colour, are set again in that case even if they were in,
which changes nothing unless somebody set them differently in between.

Not possible here: pictures, tables, charts and videos can only be moved, and tables not resized. A shape in a group,
or one that is slanted, stays where it is. An empty line gets no list and no alignment, since Google gives an empty
text no look. A new slide can be filled once it is saved. Masters, layouts, animations, notes and comments stay as
they are.

## What can't be done in a Doc

- Pictures, footnotes, equations, mentions, dates and the like are shown as a place that can't be typed over.
  So is text with a suggestion.
- Rows and columns of a table with merged cells.
- Whether a box in a list is ticked: Google doesn't say.
- Headers, footers, comments and page settings.
- Removing the paragraph in front of a table, which Google doesn't allow.

## Never tried with Google

The tests use stand-ins for [Docs](../../../../files/sync/google/tests/google/docs.rs),
[Sheets](../../../../files/sync/google/tests/google/sheets.rs) and
[Slides](../../../../files/sync/google/tests/google/slides.rs) that were written from Google's published
description of 17 December 2026. The order to try things in is in
[To try with real Google accounts](../../../../../docs/rust-redesign/google-account-checks.md). To be checked:

- how two changes to the same words come out, and how old a target revision may be;
- which style a paragraph has after two were joined;
- how merged cells are listed;
- that `drive.file` lets the Docs API write to a picked document;
- that nothing in Google's editor shows the named range, also after a copy of the document;
- **that Sheets refuses a metadata ID that is taken.** Its description calls the ID unique in the
  spreadsheet and lets a client choose it, but doesn't say what happens to a second one;
- that `modifiedTime` in Drive changes with every edit of a spreadsheet, and how soon;
- how exactly Slides gives back a place that was set, and which look a paragraph has after two were joined;
- which sign Slides reports for a list with boxes to tick.
