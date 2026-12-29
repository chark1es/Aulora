# Note rules for clients

What every client has to decide in the same way about the shared notes. Pure functions and small state
over the wire types of [`aulora-api`](../api/src/notes.rs): no network, no storage, no views and no
clock.

| Module | What it decides |
| --- | --- |
| [`library`](src/library.rs) | The views of the library from one list, the tree of folders, and what an event changes |
| [`edit`](src/edit.rs) | Writing while others write too: what to save, what to follow, and when a person decides |
| [`marks`](src/marks.rs) | What the buttons for Markdown do to a text, as one step to undo |
| [`diff`](src/diff.rs) | What differs between two texts, line by line, for conflicts and the history |
| [`rights`](src/rights.rs) | What someone may do, and why not. The server checks again |

## Use it

1. Make `Shelves` from the snapshot of `notes`, and give it every event. While `next` is set, ask for
   the next page and give it to `add`. After a new snapshot, make new ones.
2. When someone begins to write, make an `Editing` from the note. Keep `stored()` as a draft in the
   stream `notes`, under `draft_slot`, with every change. Give what is typed to `typed`, with the note as it
   is here: it says when the field has to show what others wrote instead.
3. Save after `PAUSE_MS` without typing, one save at a time. `next` says what to send. After the
   answer, call `saved` and take over the note with `applied`.
4. When the note's revision moves, ask for the note and call `follow`. Parts that nobody typed in then
   show the new text.
5. If the server answers with a conflict, ask for the note and call `next` again. `Contested` means
   that both changed the same part: show the difference, and call `accept` to go on over theirs.
