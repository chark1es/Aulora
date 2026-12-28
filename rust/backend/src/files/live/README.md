# Google documents, edited where they are

A person edits a Google Doc or a Google Sheet in Aulora, in their own name and with their own rights at Google.
Nothing is converted and nobody else gets access by it. Google Slides follow.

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

## One editor for Word files and Google Docs

`ReadGoogle` gives the same `Content::Word` as a view of a Word file, and `EditGoogle` takes the same
`WordEdit` steps. Only what a Word file doesn't have is extra: tabs, a list with boxes to tick, and the
revision, which is Google's text and not a number. A paragraph's style is Google's name, such as `HEADING_1`.

Google counts UTF-16 units over a whole tab, with one more for each table, row and cell. The wire counts
paragraphs and characters. The server keeps the tree, so clients never see Google's places. If the sizes in a
tab don't add up to what Google says, it can be read and not edited.

## An edit of a Doc

1. The server plans it on the revision that the person saw. It remembers those for half an hour.
2. It is written to `google_edits`, and then sent with `targetRevisionId`. Google puts it together with what
   others wrote since.
3. The document is read again and compared. `merged` says that others have written too. `review` lists each
   paragraph of the edit that reads differently than it should, so that the person can look.
4. If the revision is too old for Google, the server finds the places in the newer document and sends the edit
   once more. If a place is gone or changed, nothing is done and the answer is `Moved`.

## Once, in a Doc

Google has no operation IDs. So every edit also leaves a **named range** in the document, in the same request:
all of it is made or nothing. Google's editor doesn't show named ranges, and other programs can see them. The
name is random to everybody else. The next edit of the same person takes the last one away.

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
   rows or columns have moved, nothing is written and the answer is `Moved`. After half an hour it has forgotten
   the screen, and then any change of the spreadsheet counts.
2. All steps go to Google in one request, which it carries out as a whole or not at all.
3. The cells are read back. `review` lists each that holds something else by now, with what the person typed, so
   that they can put it back. **The server never does that by itself.**

**What isn't certain:** if somebody writes into the same cell between steps 1 and 2, which are about a second
apart, their text is overwritten, and neither of them is told. Google keeps it in the version history. The same
goes for rows that somebody adds in that second: then the edit lands beside its place, and `review` shows it only
for cells that were set, not for formats.

Every edit also creates **developer metadata** in the spreadsheet, in the same request, with a number that comes
from the save's ID. Google doesn't take a number twice. So an edit whose answer was lost can be sent again at once:
at most one of the two gets in. The metadata is visible only to the Google project of this server, and goes with
the first edit of the same person after ten minutes. A repeat that comes later than that, after somebody has
written, is answered with `Unsure`.

Not possible here: charts, filters, pivot tables, notes, comments, protected ranges, rules for formats, frozen
rows, and text with several looks in one cell. What is there stays as it is.

## What can't be done in a Doc

- Pictures, footnotes, equations, mentions, dates and the like are shown as a place that can't be typed over.
  So is text with a suggestion.
- Rows and columns of a table with merged cells.
- Whether a box in a list is ticked: Google doesn't say.
- Headers, footers, comments and page settings.
- Removing the paragraph in front of a table, which Google doesn't allow.

## Never tried with Google

The tests use stand-ins for [Docs](../../../../files/sync/google/tests/google/docs.rs) and
[Sheets](../../../../files/sync/google/tests/google/sheets.rs) that were written from Google's published
description of 17 December 2026. To be checked with a real account:

- how two changes to the same words come out, and how old a target revision may be;
- which style a paragraph has after two were joined;
- how merged cells are listed;
- that `drive.file` lets the Docs API write to a picked document;
- that nothing in Google's editor shows the named range, also after a copy of the document;
- **that Sheets refuses a metadata ID that is taken.** Its description calls the ID unique in the
  spreadsheet and lets a client choose it, but doesn't say what happens to a second one. If a second one is let in, a lost answer needs the same waiting as
  in Docs;
- that `modifiedTime` in Drive changes with every edit of a spreadsheet, and how soon.
