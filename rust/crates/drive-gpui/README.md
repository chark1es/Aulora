# The desktop's files

`aulora-drive-gpui` draws the files of an account. What is there and what may be done, [`aulora-drive`](../drive/README.md)
decides. It gets its account through [`aulora-feature`](../feature/README.md), and reads and writes the disk with
[`aulora-local-files`](../local-files/README.md).

**Owner:** the files worker.

| Part | What it does |
| --- | --- |
| [`model`](src/model.rs) | One for each account. It carries out what the shared state wants: requests, the store, the disk, pictures |
| [`plays`](src/plays.rs), [`open/play`](src/open/play.rs) | Films and sounds: loading them into a copy in the order that the player wants, and the player in place of the content |
| [`adding`](src/adding.rs) | What someone adds, and the question before others can see where a picture was taken |
| [`browser`](src/browser.rs), [`section`](src/section.rs) | The first page: search, Recent, My files, Shared with me, channels, Google Drive, Deleted |
| [`browser/google`](src/browser/google.rs) | What was picked in Google Drive: linking it after its terms, copying it, Google documents, and what the sync tells |
| [`managing`](src/managing.rs) | Another name, place or reader for a file, deleting it, and the question before others can read a picture. The list and an open file share it |
| [`names`](src/names.rs) | `Names`: what a file is called, for another feature that leads to it, such as a card |
| [`open/both`](src/open/both.rs) | Two versions that wait for a decision, side by side, and one version made of both |
| [`open`](src/open.rs), [`open/link`](src/open/link.rs) | An open file: saving, versions, conflicts, its content, and how it stands with Google Drive |
| [`doc`](src/doc.rs) | An open Google Doc, Sheet or presentation, all of it at once to look at, and copies of it |
| [`find`](src/find.rs) | Mod+F in what is open: the field, the count, the next and the previous place. Each view says where the words are |
| [`paper`](src/paper.rs) | Lines and tables on screen, and changing one of them. Files and Google documents share it |
| [`open/marks`](src/open/marks.rs) | Highlights, comments and drawings in a PDF, also removing those that are saved, over the pages of [`aulora-pdf-view`](../pdf-view/README.md) |
| [`canvas`](src/canvas.rs) | A presentation, one slide at a time: choosing, moving, resizing, turning and painting its shapes |
| [`album`](src/album.rs) | The pictures of an open presentation: loading those of the slide on screen, and letting go of others |
| [`grid`](src/grid.rs) | A table that scrolls in both directions to its real end, and draws only the cells in view |
| [`cells`](src/cells.rs) | How the chosen cells look, and changing that: bold and the like, number formats, colours, sizes, and showing them as one |
| [`open/undo`](src/open/undo.rs) | Taking back one's own last change of an Office file or a table, and making it again |
| [`open/zoom`](src/open/zoom.rs) | How large a picture is shown, and scrolling it |
| [`open/drawn`](src/open/drawn.rs) | A copy of a PDF with its highlights and drawings drawn into the pages |
| [`open/frame`](src/open/frame.rs) | Turning a picture and keeping a part of it |

| Route | Screen |
| --- | --- |
| `drive` | The first page, on Recent |
| `drive/channel/<id>` | The first page, on the files of a channel |
| `drive/file/<id>` | An open file |
| `drive/google/<id>` | An open Google document |
| `drive/search/all` | The first page, with what the window's own search has found |

**Finding a file:** Jump has the 50 files that were saved last. The window's search leads to `drive/search/all`, and Mod+F on
the first page goes to its field. The server looks through all names.

**What can be changed here:** text and code; cells, rows, columns and sheets of Excel and CSV files; lines, paragraphs and
tables of Word files; text, slides and shapes of PowerPoint files; and pictures, which can be turned and cut. The rules are in
[`aulora-client-edit`](../client-edit/README.md). Everything else is shown, saved to the computer, or replaced by an upload.

**Uploads and what isn't saved go on without a tab.** The model of an account stays while somebody is signed in there.
Jump keeps the list of recent files open for only two minutes after its last use, because the server is asked for that list
once a minute.

**A model tells its views only when something has changed.** A view that is told can ask for more, such as pages that come
into view, so telling it of nothing would go on for ever.

**Every kind of file can be added.** One that this app shows nothing of has its name, its size and Save. It is never opened
by itself. From a folder only what the system left there for itself stays out.

**A film begins before all of it is here.** It is loaded only once somebody presses Play. The parts go into a copy on this
computer, from where [`aulora-player`](../player/README.md) reads them and says which one comes next. The copy goes with the
player: when somebody closes it, looks at another version, leaves the file or may not read it any more.

**Pictures, films and sounds keep their place and camera data in private files.** Before one goes where others can read it, or over a file
that they can read, the screen asks once for all files. Nothing leaves until every question is answered. Escape adds
nothing. PDFs and Office files aren't looked at. For a picture that is here already the server looks, also at its older
versions, and the others can get a copy that says nothing.

**A slide shows where things are, not exactly how they look in the end.** The server doesn't tell the design's own letters or
what is in a chart, and the screen says so. A picture is a box with its name if it is turned, if it is no PNG, JPEG or WebP,
or if the presentation is Google's. A shape is saved when somebody lets go of it. With the
keyboard that is a moment after the last key, so that ten presses are one step.

**Nobody has to pass everything with Tab.** The slides, the shapes on a slide, the two lines of buttons for a shape and the
names of a workbook's sheets are one stop each. The arrow keys, Home and End go through them, and a screen reader hears
which of how many one is at. Tab comes to what is chosen, or else to where somebody was before. `kit::Walk` does that.

**Several cells are chosen** with Shift and the arrow keys, with Shift and a click, or by pulling. “Format” opens what can be
changed about them. Before cells become one, the screen says how many others hold something, since only the first is kept.
Nobody can choose a font or make a rule for colours: what the file has of those stays.

**A part of a line** gets its own look, colour, size or link while it is selected in the field. Without a selection it is the
whole line. A link is changed and taken away as a whole. It leads to a page or to an address for mail, and the screen says
where, but nothing here opens it. Lines show their parts, but not that some letters are larger than others.

**What somebody types into a cell** can become a number or a day. The screen says so, and “Keep it as text” brings the text
back. [The rules](../client-edit/README.md#what-is-typed-into-a-cell) go by the region of the device, which the app tells once
with `set_region`.

**A Google Sheet comes in pieces.** The cells in view are asked for once nobody scrolls any more. Until they are here they
say so, and nobody can type over them.

**If others were faster in a Google document,** what was typed stands beside how it reads now, with marks. Arrow keys or
buttons take or leave each change. None is chosen beforehand, also if it still reads as before: it can be another place by now. Nothing is
saved over somebody else's words unless that was chosen.

**A click counts for what was shown when the pointer went down.** Another version can come before it goes up. So a button
whose meaning follows a version has that in its ID, or asks whether it is still the same.

**Connecting to Google, picking files and disconnecting** are on the page `connections` of `aulora-ui-connections`. Drive
only leads there, and looks at the picks when somebody comes back.

**A picked file is copied to My files,** never straight into a channel: nobody has looked at it yet, and a picture can say
where it was taken.

**Everybody can use it.** A form takes the keyboard and gives it back, Escape closes it, and Page Up and Page Down go
through a document. Text that stands by itself is a `kit::paragraph` or a `kit::note`, so screen readers find it.
[A test in the app](../../apps/desktop/src/drive_tests.rs) goes the whole way with the keyboard alone.

## How long a frame takes

[`rust-frames.yml`](../../../.github/workflows/rust-frames.yml) times the frames of a workbook and a CSV file with 10,000 × 100
cells, scrolled in both directions, and of a presentation with 20 slides and 100 shapes on each. The limit is 16.7 ms in the
95th percentile. It counts what the app works out, with a screen reader on, and not the graphics card. GitHub's machines vary,
so what counts is a run on a real computer:

```sh
for what in workbook csv_file presentation; do
  cargo test --release --locked -p aulora-desktop "how_long_a_frame_takes_in_a_$what" -- --ignored --nocapture
done
```

## Not here yet

Later, in [the backlog](../../BACKLOG.md#files-section-of-the-native-apps): managing the tabs of a Google Doc.
