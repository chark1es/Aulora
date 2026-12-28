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

## Search

Titles and descriptions are sealed, and there is no index of their words. The database filters by board,
people, labels, priority and archive. The server then opens up to 100 cards for each page. A page can be
empty and still have a `next`.

## For other packages

| Package | What to connect |
| --- | --- |
| Files | Call [`may_upload`](files.rs) before taking bytes, and `file_uploaded` in the transaction that finishes the upload. Call `may_download` for every download: `false` means that it isn't a file of a board. A periodic job takes `released_files`, deletes the bytes and then calls `forget_released`. The job for abandoned uploads asks `is_shown`: does any card show this file? If not, it deletes the upload and calls `upload_deleted`, all in one transaction. Meanwhile nobody can attach the file. How old an upload has to be is for that job to decide: a client attaches it right after uploading. |
| Notifications | [`notices::tell`](notices.rs) is the one place that says whom to tell. Now it puts `board.assigned`, `board.mentioned` and `board.commented` on `user:<id>`, with a `Notice` of IDs. Those reach only connected devices, so call the durable inbox there. Ask again whether the person may see the card before showing its text. |
| Connections and GitHub | A card stores addresses that `aulora_api::board::github_link` can read, and nothing else about them. `CreateCard` takes one, for a card made from an issue. Tokens (`kanbanGithub` in 1.x) aren't here. |
| Everyone | `Link` names a channel, message, meeting, note, card or Drive file. Nobody checks the target when it is saved. The client asks the target's feature, which checks the reader. |

## Import from 1.x

Every row fits with its ID, and sealed values move as they are.

| 1.x | Here |
| --- | --- |
| `kanbanBoards` | `boards`, with `_creationTime` as `created_at` and revision 0. `memberIds` go to `board_members`. A board with `deleted` was only waiting for its cleanup. |
| `kanbanCards` | `cards`. `fileIds` go to `card_files`, after `board_files`. An archived card with a timer has none here. If a person has more than one timer, keep the oldest. |
| `kanbanComments`, `kanbanActivity` | `card_comments` with `_creationTime` as `at`, and `card_activity` |
| `files.kanbanBoardId` | `board_files` |
