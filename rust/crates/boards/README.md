# Boards in the native apps

`aulora-boards` keeps the boards of one account current: the list, open boards, open cards, searches, files on
their way to a card, and whatever someone writes or changes there. Desktop, iPhone and Android draw it. It has no
thread, clock, network, file or view. The rules for cards, columns and rights are those of
[`aulora-client-board`](../client-board/README.md), which the web client uses too.

**Owner:** the boards worker.

| Part | What it does |
| --- | --- |
| [`Carrier`](src/carrier.rs) | One for each account, beside its `Accounts`. An app talks to this one |
| [`Boards`](src/boards.rs) | Everything there is to show, and everything that someone can do. `Carrier::boards` and `Carrier::with` |
| [`Open`](src/open.rs) | One open board: `rows` of a column, its settings, and cards that are being made |
| [`Sheet`](src/card.rs) | One open card: the card with every unsaved change, comments, activity, files |
| [`Form`](src/forms.rs) | A text that someone writes, and how far it is |
| [`Setting`](src/settings.rs) | A change of a board itself |
| [`Search`](src/search.rs) | One search over all boards |
| [`Cabinet`](src/cabinet.rs) | Does what is wanted of the store, in the store's thread |

## Use it

`Carrier::new` makes one for a signed-in account. Each call returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `jobs` go to `Cabinet::run`, in the store's thread and in their order. What that returns goes to
   `Carrier::back`. Without a store, pass on what `Job::without_store` says.
3. `says` is for the views, in order.
4. `wake` says when to call `Carrier::tick`. It replaces the last one, also with none.
5. `reads` are parts of files to read away from the main thread, for `Boards::read`. `frees` are files that
   nobody needs any more.

After every use of `Accounts`, pass all of `Accounts::told` on to `Carrier::told`. The app's store has to be
authorized, which the `Talks` of the same account does.

```rust,ignore
let step = carrier.with(&mut accounts, now, |boards, now| boards.open(&board, now));
let step = carrier.with(&mut accounts, now, |boards, now| boards.step(&card, Step::Right, now));
```

**Views.** `open` and `close` a board, `open_card` and `close_card` a card, as often as there are views. All views
share one state, so a text that someone writes in one window is in the other one too. Selection, filter, scroll
position and caret belong to the view.

**A list that only draws what is in view.** `Open::rows` has a key and a revision for each row. The revision is
another one whenever the row looks different, except for the names of people and how late a card is.

**What is true now.** `fresh()` of the list, a board and a card says `Loading`, `Now`, `Old` with a time, or `Gone`
with the reason. Show the time of `Old`. With `Loading` and no connection (`is_online`), say that it isn't on this
device.

**Texts.** `write` on every keystroke, and show `text(spot)`. It is kept on the device after half a second. If the
store can't take it, `Say::Tell` says so, and it is tried again until the store has it. `save` sends it. Then
`form(spot)` is there until the server has it, with its state:

| State | Show |
| --- | --- |
| `Writing` | That it isn't saved |
| `Saving` | That it is on its way. Typing goes on |
| `Contested` | What somebody else wrote (`saved(spot)`) beside it, with `replace` and `discard` |
| `Earlier` | That an earlier start left another text here (the first of `Form::earlier`) and both can't be saved. Show it beside, with `replace` (saves this one) and `discard` (goes on with the earlier one) |
| `Refused` | The reason |
| `Unsure` | That the app ended while it was sent, so it may be there already. Offer to send it, or `discard` |

**New cards and comments** leave their field at once and go through the outbox that messages use, so neither a crash
nor a day without a connection costs them. `Open::rows` and `Sheet::coming` have them until the server does, with the
reason if it refused one: offer `send_again` and `give_up`. The app gives each of `Step::posts` to the `Talks` of the
same account, and passes on what `Say::Written` and `Talks::posted` say, with `Carrier::written` and
`Carrier::posted`. Call `posted` once after a start too.

Texts of a board work the same with `write_board`, `save_board`, `replace_board` and `discard_board`.

**Clicks.** `change`, `go`, `step`, `set`, `archive_card` and the others show at once where that is possible. While
`Open::is_waiting` is true, a card has a change without an answer: mark it. If it is refused, the change goes back,
and `Say::Tell` has the reason. `Say::Speak` is for a screen reader.

**What someone may do.** `may`, `may_card` and `may_create` ask the shared rules, and give the reason if not. Every
call asks them again by itself. The server has the last word.

**Before someone signs out,** `Boards::unsaved_mark` stands for what they wrote and the server doesn't have, and
another number means that they wrote on. `has_unsaved` asks the store, for an app that has opened no boards.

**When the app ends or the system stops it,** call `pause`, do its jobs, and wait for the store to be done with
them. Then `is_busy` says whether something would still be lost.

**Adding a file.** Others on the board get it as the app hands it over. So take the place and the camera out of a
photo, a film or a voice before `attach`, and say with `asks` if that couldn't be done. Then the file is
`Going::Asks`: show the warning with `send_anyway` and `stop`, and nothing chosen beforehand.

**Opening a file.** `Sheet::file` has its name and size. Its bytes come from `Talks::load`, which takes the ID of
any attachment.

**What didn't get in.** `strays` of an open board has the words that have no place there any more or that the server
refused: a new card whose column is gone, drafts of a removed line or a deleted card or comment, and refused comments.
Show them on the board for as long as there are some, with `put_stray` (a card into another column), `send_again` where
there is a number, copying, and `drop_stray`. None of them leaves the device before that. If access to the board ends,
`Say::Rescue` has them.

**Ask first** before `delete_card`, `delete_board`, `delete_comment` and `drop_stray`. They want what the person saw when
the question appeared: `card_seen` and `board_seen` with all that is in it, the revision of a comment, or a `Seen` of
a text that nobody else has. A line, a column and a label are removed with the words that stood there. If somebody has
changed it since, it stays, and the person hears of it.

## What it holds to

Each of these has a test:

- Only `News::Closed` ends access. Then everything of a board goes at once, on screen, in searches and in the store,
  and `Say::Rescue` hands over the words that nobody received. Offer them for copying, once.
- An open board and an open card are there again once access is back, or the workspace has boards again: when the list
  has the board, when the board has the card, and by itself with longer and longer pauses. Until the server has sent
  them, they stay gone.
- A stream that is late, or no connection, costs nobody anything. What is shown says how old it is.
- A change says what someone wants, and goes over whatever the card has become. Only the same thing changed by two
  people has to be decided, and nothing is written over unseen.
- A conflict that isn't about the revision gives the server's reason, and isn't tried forever.
- One change of a card is on its way at a time. It goes on if its view closes.
- Words that can't be read are no missing words. Nothing is written over them, they are read again, and are put
  together with what was typed since. If the two exclude each other, the person chooses, also after another restart,
  and nothing is sent before that. `Say::Tell` says so if it lasts.
- Words count as kept only once the store has said so. Until then they are here, also if their view closes.
- What was typed is there after a restart, and what was typed while the last text was on its way isn't lost.
- Words come back whatever ended the access: also those on cards that nobody has open, and those in the outbox.
- A new card or a comment is in the store until the outbox has it, and in the outbox until the server has it or the
  person throws it away.
- A new line of a checklist, a new column and a new label get their ID with the first letter, and keep it until the
  server has them. So the same text sent again, also after a restart, makes no second one. They leave only once the store
  has them, or can't take them. Then it still has an older text with that ID, and the next start knows what became of it.
- An event that comes twice counts once, and the answer to an earlier search doesn't show.

## In the store

The stream `boards` has the list, and `board:<id>` everything of a board, also whole cards that were open (the last
40) and what someone wrote there. Collection 17 has boards, summaries and columns, 18 whole cards, and 19 the time
at which a stream was last current. Drafts are in the slots `texts` and `<card>/texts`, what the outbox doesn't have yet
in `mail`, and `places` of the stream `boards` says where there are some.

## Not in here

- Changes by a click and files don't survive the end of the app. `is_busy` says that there are some.
- The search needs a connection, because a device only has the boards that were open on it.
