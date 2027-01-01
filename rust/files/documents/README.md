# Editing Office files

`aulora-documents` takes a package's bytes and gives new ones. [The parent
README](../README.md#targeted-office-edits) says how a package is rewritten, what
stays byte for byte, which edits of text and cells there are, and the limits.
This page is about what a client needs on top: models to show, structural edits
and undo.

## A session

```rust
let mut session = Session::open(Format::Docx, bytes, Limits::default())?;
let model = session.document()?.word()?;
session.apply(group, &[edit])?;
session.undo();
save(session.bytes());
```

`apply` makes a list of edits, all or none, as one step of the undo group
`group`, a number the caller picks. Steps made one after another in the same
group are undone and redone together, so typing a word can be one undo. The file
is written, checked and ready to save after every step.

Undo keeps only the entries a step changed, and gives back **the very bytes**
there were, not an equivalent package. It keeps up to 256 MiB, the oldest going
first.

Edits, models and refusals serialize with `serde`. Edits also read back, so they
can come from another process. A refusal is one of a fixed set of sentences and
carries nothing from the file.

## New files

`blank(format)` gives a document of one empty paragraph with a title and three levels
of headings, a workbook of one empty sheet, or a presentation of one title slide with
three layouts. The bytes are the same every time. They are written by this crate, and
hold no template of Microsoft's.

## Structural edits

Text and cell edits can be made many at a time. An edit of the structure or the
look must be the only one in its call. It is worked out twice: as changes to the
XML, and as what the model must be afterwards. The result is read again and must
be that model, or the edit is refused. That should never be the reason a person
sees: a file the editor can't follow is refused for what is wrong with it, when
it is opened or before the edit is made.

A structural edit can add a part, such as `word/numbering.xml`. New entries go
after all the others, whose bytes stay as they were.

## Word

`Document::word` gives paragraphs, tables and styles. A paragraph has its text,
what of it is locked and why, stretches of text that look alike, its style,
alignment and list. Paragraphs and tables are named by their place in document
order, those inside tables included. The formatting told is what the text states
itself; a style's own is told with the style.

| `WordEdit` | Does |
| --- | --- |
| `Link` | Lets a range lead to a page or an address for mail, changes the link that it is in, or takes links away with their address |
| `FormatText` | Bold, italic, underline, strike, size, colour and font for a range, cutting runs where it starts and ends; or clears them |
| `FormatParagraph` | Style, alignment, bulleted or numbered list and its level |
| `SplitParagraph`, `JoinParagraphs`, `RemoveParagraph` | What Enter, Backspace at the start and deleting a line need |
| `InsertTable` | An empty table after a paragraph |
| `InsertRow`, `RemoveRow`, `InsertColumn`, `RemoveColumn` | New cells look like their neighbours |

An empty paragraph takes text, formatted as its mark says.

A paragraph put in a list joins the list beside it if that is of the same kind,
and otherwise starts one of its own.

### What Word edits refuse

- A document that is signed, protected or has tracked changes switched on.
- Formatting across a field, a tracked change, a locked control or an object.
- Splitting inside a link, a control or a field.
- Joining or removing a paragraph that ends a section, or that holds half of a
  bookmark, comment or field; removing one that holds a note, a comment or a
  control, or the last one a cell needs.
- Adding or removing a row or column that merged cells reach into.
- A document whose markup uses no prefix for WordprocessingML, or a paragraph
  whose properties don't come first, which no known writer makes.

## PowerPoint

`Document::deck` gives the slides in the order shown, with each one's layout,
and every shape from back to front: its kind, geometry, fill, line and text. A
placeholder that says nothing of where it is gets the place its layout or master
gives it, marked `inherited`. A colour from the theme isn't told as `fill`, since an
edit would write it out. `shade` says how it looks, as `background` does for what is
behind the slide, and both are only for showing. `Document::image` gives the bytes of
a picture by the name of its part.

| `SlideEdit` | Does |
| --- | --- |
| `MoveSlide`, `RemoveSlide` | The slide's section goes along, and a removed slide's notes |
| `AddSlide` | An empty slide with a layout's placeholders, but for dates, footers and numbers |
| `DuplicateSlide` | A copy with notes of its own that shares pictures and media |
| `PlaceShape` | Position, size, rotation and flips, in EMU |
| `StyleShape` | A solid fill or none, and the line's colour and width |
| `FormatText`, `FormatParagraph`, `SplitParagraph`, `JoinParagraphs` | As Word's, with an indent level |

Slides are named by their number, shapes by their ID, and text by the shape's
`text` number and the paragraph's.

### What PowerPoint edits refuse

- A signed presentation or one with a modify password.
- Copying a slide that holds a chart, diagram, comment or embedded object: the
  copy would share it, and a change to one would change both.
- Removing the only slide, or one that a custom show or another slide's link
  needs.
- Moving a shape inside a group, resizing a table, turning a table or chart, and
  whatever a shape's locks forbid.
- Formatting a field, or a slide where two shapes share an ID.

## Excel

`Document::workbook` gives what is around the cells: each sheet's name, whether
it is hidden, its columns and rows that have a size of their own, merged cells and
frozen panes, and the formats. The cells are in `Document::outline`, where `style`
is a format's number. A colour from the theme isn't told as a colour.

| `SheetEdit` | Does |
| --- | --- |
| `FormatCells` | Number format, font, size, colours, bold and the like, alignment and wrapping, for up to 100,000 cells, blank ones too |
| `SetColumnWidth`, `SetRowHeight` | A size, or back to the default |
| `InsertRows`, `RemoveRows`, `InsertColumns`, `RemoveColumns` | Everything that names the cells moves along |
| `MergeCells`, `UnmergeCells` | |
| `AddSheet`, `RenameSheet`, `MoveSheet`, `RemoveSheet` | |

**When cells move, so does everything that names them:** formulas on every
sheet, defined names, charts, pictures, merged cells, conditional formats,
validations, links, filters and page breaks. On the other sheets that includes
lists to choose from, sparklines and newer conditional formats, which Excel keeps
apart, columns of tables, and shapes that show a cell. A reference to what was taken out
becomes `#REF!`. Shared formulas in the sheet are written out one by one.

**A new text takes the place of the whole cell's, in one format.** What was bold in
only a part of it isn't any more, as after typing over a cell in Excel.
`Document::parted` names the cells that have such texts, so that a client can say so
before.

A stored result is kept if its formula reads the same cells as before. It is
dropped if a range it reads grew, shrank or went, if it asks where a cell is, or
if its inputs can't be named, and so is whatever depends on it. The calculation
chain goes, and Excel makes it again. Charts whose cells changed in number are
listed in `stale_caches`.

### What Excel edits refuse

- A protected sheet, or a workbook with a reservation password.
- A workbook with two sheets of one name, or widths of a sheet whose columns are
  listed twice.
- Formats, while a cell names a format that isn't there, or a format a font or
  fill. The new one would take that number and change how other cells look.
- Moving rows or columns of a sheet with a table, pivot table, comments, a data
  table, a saved sort, sparklines or newer conditional formats; or that a pivot
  table reads; or where it would cut an array formula or change what one reads.
- Any formula that can't be read well enough to know what in it is a reference.
- Merging over a table, or cells of which any but the first holds something.
- Changing the order of sheets while a formula reads a span of them.
- Removing a sheet that anything else names, or the only one in sight.
- Renaming a sheet, or moving its rows or columns, while a button or a list box
  on any sheet uses its cells.

## What names something that isn't there

Files name formats, lists, slides and relationships that are missing, and programs
show them without. Whatever an edit adds takes a number or a name that nothing names
yet, so that nothing else changes with it: a list in Word, a number format in Excel, a
slide's ID and relationships in PowerPoint, and every new part. Only where a format's
place in its list is its number, there is no choice, and the edit is refused.

A new colour in Excel is never fill 0 or 1, which Excel shows as none and as grey dots
whatever the file says. A list with fewer than two gets those first.

A sheet's name is the user's to choose. If a formula already names a sheet that isn't
there, a new or renamed sheet of that name is the one it reads, as in Excel. The
workbook then says that everything is to be worked out when it is opened. Until a
program does that, the stored result stays, and a client shows the old one.

## An edit made for an older version

`Document::loses` says all that an edit takes away for good: a removed paragraph, row, column, slide or sheet with
its looks, the very pictures, the speaker's notes and whatever else goes along. Compare it before an edit that
somebody made for one version is made to a newer one. If it isn't the same, somebody else has changed what would go.
The server does that in [`fit`](../../backend/src/files/engines/fit/mod.rs) and refuses the edit.

Three more questions belong to it. `Document::ids` says what a file knows its slides or its sheets by: two slides can
look the same, and a sheet can get the name of another one. A new one gets a number by chance. The next one after the
highest could be that of a slide that somebody has just removed, and other programs do that, so what PowerPoint and Excel
write into each one is compared too. `Document::reads` says which cells a
formula would read, on which sheets, whether that is all, and whether it goes through a name. What names and tables stand
for is in `Document::defined`, with how many rows of a table are its headers and its totals. `Document::conditions` has
what else changes a result: hidden rows, filters, areas that a formula fills, and how the file calculates. Only the formulas that were there move along when rows do. `Document::inherited` says
which format a cell gets that isn't there yet. What an
edit puts something else in place of, such as a link or a colour, is in the models.

Files that go through another program in between can differ in their markup alone. They are refused too, and the
person makes the edit again in the newest version. Parts such as pictures are compared by their size and checksum.

## Checks

As for [the other edits](../README.md#independent-checks), in the same run.
`compare.py` also checks that every relationship leads somewhere and every new
part has a type, and reads the paragraphs against a list written by hand.
`looks.py` asks LibreOffice how the text, paragraphs and tables look.

If LibreOffice goes away while it reads a file, a fresh one gets the same file
once more. A second failure counts as the file's. If the second reading works,
the case passes, and the run has a warning with its name.

**For the real Word, Excel and PowerPoint,** which no workflow has, `tests/owner.rs`
makes a folder of files, each edited in one way, with a page that says what to
see in them. The workflow keeps it as `files-for-word-excel-powerpoint`.

**The acceptance corpus** is whole synthetic files: a letter with styles, a
header, a table in a table, a comment, a note, a picture, a field and an unknown
part; a presentation with a master, layouts, notes, a group, a table, a picture,
sections and transitions; and a workbook with several sheets, formulas across
them, a named range, merged cells and a chart. Each is edited, and
`pages.sh` has LibreOffice print it before and after and PDFium draw the pages.
A page the edit wasn't about must be the same to the pixel, and one it was about
must differ. Rotated, scanned and mixed-size PDFs are in
[the PDF engine's own checks](../pdf/README.md#checks).

`../fuzz.sh documents 60` fuzzes packages, and then edits: `structure` of any
document body, `deck` of any slide, presentation and layout, and `workbook` of any
sheet, list of sheets and formats. Whatever file is accepted, an edit is made and
can be undone to the very bytes, or is refused for what is wrong. "The edited file
failed its check" counts as a fault. A name at the end runs one target alone.

## Not covered

Word, Excel and PowerPoint have not opened any output. Headers, footers, notes,
comments and text boxes in Word, and slide notes, layouts and masters, can't be
edited. Pictures can't be added. New text can't hold a tab or a line break.
