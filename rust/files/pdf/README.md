# PDF pages: text, ink, comments and annotated copies

`aulora-pdf` reads the pages of a PDF and adds to them. [Highlights](../README.md#pdf-highlights)
came first, and what is said there of incremental updates, refusals and limits
holds for everything here: the output is the file given, byte for byte, and an
update after it. A signed file is never changed.

```rust
let document = Document::open(&bytes, Limits::default())?;
document.pages();            // size, crop, rotation and unit of each page
let text = document.text(0)?;       // characters, and where each stands
document.annotations(0)?;           // what is on the page already
let quads = text.quads(12..40);     // a selection, ready to highlight

let mut session = Session::new(document);
session.add(group, Mark::Highlight(..))?;   // or Mark::Ink, Mark::Comment
session.undo();
let saved = session.save()?;                 // one update, however many marks
let copy = session.export(Flatten::default(), Limits::default())?;
```

Pages, text, annotations and marks serialize with `serde`, so a client on the
other side of a process or a network can use them.

`blank()` gives a new PDF of one empty A4 page.

## Undo

Marks that aren't saved are a list in the `Session`. Each edit names an undo
group, a number the caller picks; edits made one after another in the same group
go together. Undoing everything gives back the file as it was opened. A mark
that was saved is part of the file: see below.

## Marks

| Mark | Written as |
| --- | --- |
| Highlight | `/Highlight`, multiplied onto the page |
| Ink | `/Ink`: each stroke's points as given, round ends, one point a dot |
| Comment | `/Text`: a small note, upright on a turned page, and its text |

Every one has an appearance of its own, so readers needn't draw it their way.

**`Document::change` takes marks off again**, in the same update as new ones. A mark
is found by its name on its page, and what it says has to be what the caller saw.
It is refused if there are two of that name, if it is locked, or if another comment
answers it. The window of a comment goes with it. Links and form fields belong to
the document and stay. **It isn't redaction:** the objects are still in the earlier
part of the file.

## Text

`PageText` holds the page's text and a `Glyph` for each character drawn, with a
quadrilateral from the start of its advance to the end. Blanks and line breaks
that no glyph stands for are put in where a gap shows one. The order is the
order the page draws in, which is not always the order it reads in.

It knows the simple fonts and their encodings, `/ToUnicode` maps, composite fonts
with `Identity-H` or a Unicode encoding, forms, and the widths of the standard
fonts. It doesn't open font programs. **What it can't tell it says:** the
character reads U+FFFD and `complete` is false. Text in a picture, as in a scan
without a text layer, isn't there to be read.

## Marks for an earlier version

`Seen` makes sure that a mark goes onto the page that the person saw: the same object, of the same size. Another
version of a file can have the same pages with other words on them. `Document::shows_same` compares what two versions
of a page show, by its contents, its fonts and pictures and everything they use, but for the marks. The fields of a form
are annotations too, but what is filled in there and how it looks counts as the page's own. Ask it before marks
that were placed on one version are added to a later one.

## Annotated copies

`flatten` draws annotations into the pages with their own appearances, and takes
them off the list. Links, form fields, hidden annotations and any without an
appearance stay annotations. So do comments, and marks that somebody has written
something to or answered: their words aren't in the picture, and nobody could
open them any more. `Flatten::comments` draws these too. The result counts what
was drawn and kept.

**It is an update like any other, so the original can still be got out of the
copy.** It is not redaction.

A page is refused if its content restores more graphics states than it saved, or
can't be read, because what is added after it would then be drawn elsewhere.

## Encrypted and damaged files

Both are refused when the file is opened, with the reason: `the file is
encrypted` and the like. An encrypted file would have to be decrypted to be
added to, and one without a sound cross-reference written anew, which would
change a file rather than add to it. [The backlog](../../BACKLOG.md#pdf-highlights-m0d)
keeps both. A client can still show such a file with PDFium.

## Limits

Beside those of the highlights: 1,000,000 points of ink in a call, 1,000,000
glyphs and 10,000,000 steps on a page, forms 16 deep. Work is bounded by these
counts; no clock is read.

## Checks

As for [highlights](../README.md#pdf-checks), and in the same run:

- `text.py` compares every character with PDFium's, in order, and that PDFium's
  box for it is centred within the glyph's.
- `pdfium.py` and qpdf read ink and comments back, and every pixel away from
  them is as it was.
- `flat.py` renders each page of a flattened copy and of the file it was made
  from: they may differ in one pixel in five thousand. qpdf finds only the pages
  drawn on written anew.
- `selftest.py` plants faults that each of these must report.

`../fuzz.sh pdf 60` fuzzes whole files and content streams.

## Not covered

Acrobat, Preview and browser viewers, and printing, still need someone to look.
Changing an annotation that is in the file, filling in forms,
vertical text, right-to-left order, and text that only a font program explains.
A file that says it is PDF/A still says so with a mark in it, although a mark can
be more than that standard allows.
