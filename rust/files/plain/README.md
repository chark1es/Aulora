# Images, text, Markdown, CSV and code

`aulora-plain` reads and edits the files that aren't Office files or PDFs. It
takes bytes and gives bytes, has no database, network, clock or async code, and
is safe Rust with `#![forbid(unsafe_code)]`. Nothing a file holds is ever run:
code is text, and a CSV field that starts with `=` is shown and stored as it is.

Every edit names an undo group, a number the caller picks. Edits made one after
another in the same group are undone and redone together. Undoing everything
gives back the bytes that were opened. Edits and models serialize with `serde`;
a refusal is one of a fixed set of sentences and carries nothing from the file.

## Text, Markdown and code

```rust
let mut file = TextFile::open(&bytes, TextLimits::default())?;
file.apply(group, &[TextEdit { start, end, seen, text }])?;
let saved = file.to_bytes();
```

- UTF-8 only. A byte-order mark, line endings of each kind and a missing last
  one stay as they were. UTF-16, other encodings and files with a NUL are
  refused.
- Offsets count bytes of the text without its mark. An edit states what it
  replaces, and can't split a character or a CR LF pair.
- A line break in new text takes the form of the line it lands in.
- `Kind::of` picks how to show a file from its name. `find` searches, with or
  without case.

## CSV

`Grid::read` gives each field with where it stands, so that setting one changes
its own bytes only. A field that was in quotes stays in them. The delimiter is a
comma, semicolon, tab or bar, worked out from the first 20 rows or given. A
first line such as `sep=;` names it, as in Excel, and is no row.
`CsvEdit` sets a field and adds or removes a row or column. A table whose quotes
don't match can only be edited as text.

## Images

`Picture` decodes PNG, JPEG and WebP. Turns and crops are kept as a list and
made once, on the picture as it was opened, when it is saved.

- The dimensions a header claims are judged before anything is decoded.
- A camera's note about which way up it was is followed.
- 16-bit PNG and colour profiles are kept, and so is what a PNG says about its
  gamma and colour space. A lossy WebP is saved as a lossless one, which is
  larger.
- The size on paper is kept, if a PNG's `pHYs` or a JPEG's JFIF header says it.
- **A JPEG is compressed again, once, at quality 95.** `ImageModel::lossy` says
  so before the save.
- **An edited picture loses its Exif, XMP and text notes**, which can hold a
  small copy of what was cropped away, or a place. `Saved::dropped_metadata`
  says when there were any. The second picture with which phones make a JPEG
  brighter goes too.
- Refused: animated PNG and WebP, whose frames would be lost; JPEG with four
  colours, which is meant for print; a JPEG that was cut off.

## Limits

| Limit | Default |
| --- | --- |
| Text, and undo steps kept | 16 MiB, 64 MiB |
| CSV rows, columns, fields | 1,000,000, 16,384, 5,000,000 |
| Image file, side, pixels | 100 MiB, 20,000, 60 million |

Work is bounded by these sizes; no clock is read.

## Checks

```sh
export AULORA_PLAIN_OUT=$(mktemp -d)
cargo test --locked -p aulora-plain
cargo test --locked -p aulora-plain --test oracle -- --ignored
python3 -I plain/oracle/check.py "$AULORA_PLAIN_OUT"
./fuzz.sh plain 60
```

`check.py` decodes the PNGs and reads the tables with Python's standard library
and makes the same edits itself. JPEG and WebP are checked only by this crate's
own tests, with the decoders it uses.

## Not covered

Markup, colour management, further image formats, paging for larger text files,
other encodings and syntax colouring.
