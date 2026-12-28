# Boards

Boards with columns, labels, cards, comments, activity and a work timer. The wire types are in
[`aulora_api::board`](../../../crates/api/src/board.rs), the tables in
[`0900_board.sql`](../../migrations/0900_board.sql).

## Rights

The addon `kanban` must be on, and every request needs `ViewKanban`.

| To | One also needs |
| --- | --- |
| see a private board | to be on its list, or `ManageKanban` |
| add, edit, move, archive and restore cards, start a timer | `EditKanban` |
| attach and remove files | `EditKanban` and `AttachFiles` |
| comment, change and delete one's own comments | `CommentKanban` |
| create, change, share, archive, delete boards, delete cards, moderate comments, stop anyone's timer | `ManageKanban` |

A board that someone can't see is `not_found`, whatever they ask. What they see and may not do is
`denied`, and so is every change of something archived.

## How it holds together

- **One lock for each board.** Every command on a board locks its row first. Limits, positions and the
  check that a column is still used are therefore counted on the current state.
- **Places.** A move names the card to stand in front of, never a number. The server numbers the
  column again. If that card has left the column, the answer is a conflict.
- **Two editors.** `UpdateCard` and `UpdateBoard` name the revision that they started from. On a
  conflict nothing is saved, and the client compares. Moves, comments, files and the timer don't
  change a card's revision.
- **The timer** stops in the same transaction that archives the card or board, or takes away what its
  owner needs to start it: a role, the board, membership, the account, the addon, or a timeout.
- **Deleting** hides everything at once. A job removes the rest in batches and can start over.
- **What can't be opened** is shown as `damaged` and can't be edited, so that it isn't overwritten.

## Streams

`boards`, `board:<id>` and `card:<id>`, with the events that the wire types describe. Stored events hold
only IDs. A reader who couldn't see a private board gets an event without data for it.

## Notices

1.x told nobody. [`notices::tell`](notices.rs) puts `board.assigned`, `board.mentioned` and
`board.commented` on `user:<id>`, with a `Notice` of IDs, for the devices that are connected. It wakes the
others through [notifications](../notifications/README.md), by each person's own preferences.

| What | Whom | Wakes |
| --- | --- | --- |
| Assigned, mentioned | That person | Like a mention in a channel |
| A comment | The people on the card and who made it | **Quiet by default:** once an hour for each card and person, and never in Do Not Disturb or at the level "mentions". Muting the workspace silences it too |

Nobody hears of what they did themselves, or of a board that they can't see when the wake leaves. An edited
comment tells nobody. Deleting a card takes its wakes back.

## Search

Titles and descriptions are sealed, and there is no index of their words. The database filters by board,
people, labels, priority and archive. The server then opens up to 100 cards for each page. A page can be
empty and still have a `next`.

## For other packages

| Package | What to connect |
| --- | --- |
| Files | Call [`may_upload`](files.rs) before taking bytes, and `file_uploaded` in the transaction that finishes the upload. Call `may_download` for every download: `false` means that it isn't a file of a board. A periodic job takes `released_files`, deletes the bytes and then calls `forget_released`. The job for abandoned uploads asks `is_shown`: does any card show this file? If not, it deletes the upload and calls `upload_deleted`, all in one transaction. Meanwhile nobody can attach the file. How old an upload has to be is for that job to decide: a client attaches it right after uploading. |
| Notifications | Connected. See [notices](#notices). It asks `may_see_card` just before a wake leaves. |
| Connections and GitHub | A card stores addresses that `aulora_api::board::github_link` can read, and nothing else about them. `CreateCard` takes one, for a card made from an issue. Tokens (`kanbanGithub` in 1.x) aren't here. |
| Everyone | `Link` names a channel, message, meeting, note, card or Drive file. Nobody checks the target when it is saved. The client asks the target's feature, which checks the reader. |

## Import from 1.x

[`import.rs`](import.rs) takes every row with its ID and time, and moves sealed values as they are.

| 1.x | Here |
| --- | --- |
| `kanbanBoards` | `boards` with revision 0, and `memberIds` in `board_members` without deleted accounts. A board with `deleted` was only waiting for its cleanup, and stays behind with its cards. |
| `kanbanCards` | `cards`, and `fileIds` in `card_files`. A timer whose owner couldn't start it any more, or who has another one, stops with the time until the freeze. |
| `kanbanComments`, `kanbanActivity` | `card_comments` and `card_activity` |
| `files.kanbanBoardId` | `board_files`. The rest of the file is for the files feature, which must take the same rows. |

Verification compares every row. It also asks for every person which boards they see, and compares that with
the rule of 1.x on the lists in the export.
