# Google documents, edited where they are

A person edits a Google Doc in Aulora, in their own name and with their own rights at Google. Nothing is
converted and nobody else gets access by it. Google Sheets and Slides follow.

| File | What is in it |
| --- | --- |
| [`mod.rs`](mod.rs) | Reading, and an edit from the request to its answer |
| [`doc.rs`](doc.rs) | What Google sends, as a tree with sizes, and as the model of a Word file |
| [`plan.rs`](plan.rs) | Steps of an edit as Google's requests |
| [`fit.rs`](fit.rs) | The places of an edit in a newer document, and the look at the result |
| [`journal.rs`](journal.rs) | What was sent and what came of it |

## One editor for Word files and Google Docs

`ReadGoogle` gives the same `Content::Word` as a view of a Word file, and `EditGoogle` takes the same
`WordEdit` steps. Only what a Word file doesn't have is extra: tabs, a list with boxes to tick, and the
revision, which is Google's text and not a number. A paragraph's style is Google's name, such as `HEADING_1`.

Google counts UTF-16 units over a whole tab, with one more for each table, row and cell. The wire counts
paragraphs and characters. The server keeps the tree, so clients never see Google's places. If the sizes in a
tab don't add up to what Google says, it can be read and not edited.

## An edit

1. The server plans it on the revision that the person saw. It remembers those for half an hour.
2. It is written to `google_edits`, and then sent with `targetRevisionId`. Google puts it together with what
   others wrote since.
3. The document is read again and compared. `merged` says that others have written too. `review` lists each
   paragraph of the edit that reads differently than it should, so that the person can look.
4. If the revision is too old for Google, the server finds the places in the newer document and sends the edit
   once more. If a place is gone or changed, nothing is done and the answer is `Moved`.

## Once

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

## What can't be done here

- Pictures, footnotes, equations, mentions, dates and the like are shown as a place that can't be typed over.
  So is text with a suggestion.
- Rows and columns of a table with merged cells.
- Whether a box in a list is ticked: Google doesn't say.
- Headers, footers, comments and page settings.
- Removing the paragraph in front of a table, which Google doesn't allow.

## Never tried with Google

The tests use [a stand-in](../../../../files/sync/google/tests/google/docs.rs) that was written from Google's
published description of 17 December 2026. To be checked with a real account:

- how two changes to the same words come out, and how old a target revision may be;
- which style a paragraph has after two were joined;
- how merged cells are listed;
- that `drive.file` lets the Docs API write to a picked document;
- that nothing in Google's editor shows the named range, also after a copy of the document.
