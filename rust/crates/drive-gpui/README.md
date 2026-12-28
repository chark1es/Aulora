# The desktop's files

`aulora-drive-gpui` draws the files of an account. What is there and what may be done, [`aulora-drive`](../drive/README.md)
decides. It gets its account through [`aulora-feature`](../feature/README.md), and reads and writes the disk with
[`aulora-local-files`](../local-files/README.md).

**Owner:** the files worker.

| Part | What it does |
| --- | --- |
| [`model`](src/model.rs) | One for each account. It carries out what the shared state wants: requests, the store, the disk, pictures |
| [`browser`](src/browser.rs), [`section`](src/section.rs) | The first page: search, Recent, My files, Shared with me, channels, Google documents, Deleted |
| [`open`](src/open.rs) | An open file: saving, versions, conflicts, and its content |
| [`look`](src/look.rs) | What a file holds as lines and tables, and which step a change on screen is. It draws nothing |

| Route | Screen |
| --- | --- |
| `drive` | The first page, on Recent |
| `drive/channel/<id>` | The first page, on the files of a channel |
| `drive/file/<id>` | An open file |

**What can be changed here:** text and code, cells of Excel and CSV files, and lines of Word and PowerPoint files.
Everything else is shown, saved to the computer, or replaced by an upload.

**A model tells its views only when something has changed.** A view that is told can ask for more, such as pages that come
into view, so telling it of nothing would go on for ever.

## Not here yet

- Google documents are listed and can't be opened. Picking, linking and disconnecting have no screen. The shared state has all
  of it.
- Formats, new rows, sheets, slides and paragraphs; marks in a PDF; turning and cropping a picture.
- Two versions side by side. "Look at it" shows one after the other.
