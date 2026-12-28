# Board rules for clients

What every client has to decide in the same way about boards and cards. Pure functions over the wire
types of [`aulora-api`](../api/src/board.rs): no network, no storage, no views and no clock.

| Module | What it decides |
| --- | --- |
| [`live`](src/live.rs) | One open board: what an event changes, and where a card is while its move has no answer |
| [`rights`](src/rights.rs) | What someone may do, and why not. The server checks again |
| [`detail`](src/detail.rs) | One open card: changes on their way, comments in order, activity |
| [`edit`](src/edit.rs) | A change to a card while others change it too, and drafts of texts |
| [`day`](src/day.rs) | The days of a card, which are in UTC as in 1.x |
| [`links`](src/links.rs) | How to ask for the title of what a card links to |
| [`filter`](src/filter.rs) | Which cards are shown |
| [`lib`](src/lib.rs) | The list of boards, the order of columns, and the time on a card |

## Use it

1. Make a `Live` from the snapshot of `board:<id>`, and give it every event. After a reconnect with a
   new snapshot, call `replace`.
2. To move a card, ask `step` for a key or a menu, or make a `Slot` from where it was dropped. `go`
   moves it on screen and returns the command. Without a command there is nothing to send.
3. Give the answer to `answered`. A refused card goes back. One that worked never jumps, whichever
   comes first, the answer or the event.
4. For one card, make a `Detail` from the snapshot of `card:<id>`, and give it every event. Show
   `card()`, which has what is on its way.
5. To change a card, make a `Change`. Give it to `expect`, then send what `over` returns, one at a
   time. After the answer, call `saved` if it worked, and `settled` in any case.
6. If the server answers with a conflict, ask for the card, give it to `received`, and call `over`
   again. `Contested` means that somebody changed the same thing: show theirs, and let the person
   decide. Text goes on after `Writing::accept`.
7. Keep a longer text as a draft while it is written: `Writing::stored` and `Writing::restored`.
