# Board rules for clients

What every client has to decide in the same way about boards and cards. Pure functions over the wire
types of [`aulora-api`](../api/src/board.rs): no network, no storage, no views and no clock.

| Module | What it decides |
| --- | --- |
| [`live`](src/live.rs) | One open board: what an event changes, and where a card is while its move has no answer |
| [`rights`](src/rights.rs) | What someone may do, and why not. The server checks again |
| [`edit`](src/edit.rs) | What to do when two people changed the same card |
| [`filter`](src/filter.rs) | Which cards are shown |
| [`lib`](src/lib.rs) | The list of boards, the order of columns, and the time on a card |

## Use it

1. Make a `Live` from the snapshot of `board:<id>`, and give it every event. After a reconnect with a
   new snapshot, call `replace`.
2. To move a card, ask `step` for a key or a menu, or make a `Slot` from where it was dropped. `go`
   moves it on screen and returns the command. Without a command there is nothing to send.
3. Give the answer to `answered`. A refused card goes back. One that worked never jumps, whichever
   comes first, the answer or the event.
4. After a conflict of `UpdateCard`, ask for the card and call `again`. It returns the change to send
   now, or the fields that both people changed. Keep what was typed until that is decided.
