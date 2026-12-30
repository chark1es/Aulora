# Shared notes

A library of Markdown notes with nested folders, tags and a history. The wire types are in
[`aulora_api::notes`](../../../crates/api/src/notes.rs), the tables in
[`1000_notes.sql`](../../migrations/1000_notes.sql). Private notes about a member are another feature.

## Rights

The addon `notes` must be on, and every request needs `ViewNotes`. Everyone who has it reads every note,
as in 1.x.

| To | One also needs |
| --- | --- |
| create notes and folders | `CreateNotes` |
| edit, move, archive and restore notes, rename and move folders, create and change tags | `EditNotes` |
| delete notes, folders and tags | `DeleteNotes` |

`ManageNotes` decides nothing on the server, as in 1.x.

## How it holds together

- **Saving** names the revision that the edit started from. If the note has changed, nothing is saved and
  the client compares the two.
- **History.** Each change keeps a sealed snapshot from before and after it, with its author. The last 100
  stay. Saving without a change adds none. Deleting a tag takes it off all notes without a revision.
- **Folders and tags** change one at a time, under a lock that every note edit shares. So no circle, no
  note in a deleted folder, and no more than the limits: 2,000 notes, 500 folders and 200 tags.
  Renaming or moving a folder and changing a tag name the revision that someone saw, as saving
  a note does.
- **Deleting** a note, a folder or a tag names the revision that the person saw when they were asked. If it has
  another one by then, it stays. An older client doesn't name one. Deleting a note closes its history at once. A job removes the revisions.
- **What can't be opened** is shown as `damaged` and can't be edited, so that it isn't overwritten.

The stream `notes` carries the library with a short preview of each note, not the bodies. The preview is
sealed in a column of its own. If the library is too large for one message, `ListNotes` has the rest.
All notes, unfiled ones, archived ones and those with a tag are views of that list in the client.

## Search

Names, titles, bodies and revisions are sealed, as in 1.x. There is no index, because it would tell a
reader of the database what the notes say. So a search opens the notes themselves:

- One page looks at 300 notes, the last changed first, or stops earlier after 16 MB. `scanned` says how
  many, and `next` leads to the older ones. **While `next` is set, say that older notes haven't been
  searched.**
- A note matches if it has any of the words, or a word that starts with one. Not the middle of a word.
  Case, width and the way an accent was typed don't matter.
- Hits are ranked inside a page. Scores can be compared between pages.
- Archived notes are found and marked. Folder and tag names aren't searched.

## Import from 1.x

[`import.rs`](import.rs) takes every row with its ID and times, and moves sealed values as they are.

| 1.x | Here |
| --- | --- |
| `noteFolders` | `note_folders`. A folder whose parent is gone is at the top. |
| `noteTags` | `note_tags` |
| `notePages` | `notes`, with a `preview` made from the text |
| `noteRevisions` | `note_revisions`. 1.x stored no number. The newest row gets the note's revision, and each older one has one less. |

Verification compares every row, and that the numbers of each note follow each other.
