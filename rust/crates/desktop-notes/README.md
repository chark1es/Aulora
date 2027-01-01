# Notes on the desktop

`aulora-desktop-notes` draws the shared notes of a workspace. [`aulora-notebook`](../notebook/README.md) decides
everything, also for the phones.

**Owner:** the documents worker.

| Part | What it does |
| --- | --- |
| [`model`](src/model.rs) | The notes of one account, for all tabs and windows |
| [`view`](src/view.rs) | A tab, for as long as somebody is signed in |
| [`library`](src/library.rs) | Folders, tags, the archive, the search, and what can be done with them |
| [`sent`](src/sent.rs) | Whether an answer is still about what stands in the form above the library |
| [`list`](src/list.rs) | The notes, of which only those in view are drawn |
| [`note`](src/note.rs) | Reading and writing, conflicts, and notes that somebody deleted |
| [`details`](src/details.rs) | Beside a note: its folder, tags and links, or its history |
| [`compare`](src/compare.rs) | What differs between two texts |

The app calls `register` once, and `attend` for each server that somebody is signed in to. That only looks into the
store of this computer: if an earlier start couldn't save something, exactly that is sent. The library comes when
somebody opens Notes, searches, or opens Jump, which has the titles that changed last.

## Routes

`notes` is the library, `notes/note/<id>` a note, and `notes/search/all` the library with what somebody looks for.
All library tabs of an account show the same search.

## Keys

| Key | Does |
| --- | --- |
| Up, Down, Page Up, Page Down, Home, End | Go through the notes, or scroll a text |
| Enter | Opens the note. With Control or Command in a new tab, with Shift in the other pane |
| Down or Enter in the search field | Goes to what it found |
| Enter or Space on one of "Sort by" | Puts every list of this account in that order, also after a restart |
| Control or Command with B, I, S | Bold, italic, and save now |
| Escape | Closes the form, the panel at the side or the search |
