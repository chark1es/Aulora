# People and conversations

`aulora-people` has everything about the people of a workspace that isn't a setting: who is there, private notes about
them, and conversations with them. It is the same for every native client, and has no thread, clock, network, file or
view.

**Owner:** the phones' people worker. Profiles, moderation, bans, one's own status, and changes to a channel are in
[`settings`](../settings/README.md). Nothing here repeats them.

| Part | What it does |
| --- | --- |
| [`People`](src/people.rs) | One for each account. What is known, what is asked, and what is on its way |
| [`Listed`, `Of`](src/list.rs) | The members in the sections of the server, or by a part of their name |
| [`Noted`](src/notes.rs) | A private note, with what isn't saved and what another device made of it |
| [`Choosing`](src/choosing.rs) | Whom someone chooses for a new conversation |
| [`offers`, `Offer`, `blocked`](src/places.rs) | What someone can do with a channel for themselves: join, leave, hide, pin |
| [`picture`](src/known.rs) | Whether someone has uploaded a picture, or which one to draw |
| [`words`](src/words.rs) | Statuses in words that every app shares |
| [`colors`](src/colors.rs) | Colours for roles, and the nearest shade that can be read on a page |

## Use it

An app has one `People` for each account, where its `Accounts` is. Each call that changes something returns a `Step`. Do
all of it before the next call: `dos` go where those of `Accounts` go, `says` is for the views, and `wake` says when to
call `People::tick`. It replaces the last one, also with none. After every use of `Accounts`, pass all of
`Accounts::told` on to `People::told`. Draw again after each step.

**Members.** `People::open` when a view shows a list, `People::close` when it is gone. `People::listed` has the groups. Call
`People::more` near the end, and `People::search` for each change of the field above it. The list for choosing people has a
search of its own.

**Beside messages.** `People::show` names everybody whom other views show now. Then `People::picture` and
`People::presence` know them, and stay current.

**Notes.** `People::open_note`, `write_note`, `save_note`. If `Noted::meanwhile` has something, another device was faster:
`undo_note` takes its words, and `insist_note` keeps those of this one.

**Conversations.** `People::talk_to` takes a `Choosing`. `Say::Open` comes once the conversation can be opened. For a menu,
ask `offers`, then `Offer::question` whether to ask first, then call `People::act`.

**When the app ends.** Seal and keep `People::keep`, which has the notes that aren't saved, and give it to `People::restore`.
Write nothing there before it was read. If that comes late, what was typed meanwhile stands beside it.

## What it holds to

- Nothing is changed later than the person expects: without a connection nothing is sent, and it says so.
- Without a connection nobody is said to be there. The list stays, and is marked as old.
- Sections move a moment after someone came or went, so that a busy workspace asks once and not for each of them. Their
  own status is current at once.
- Whoever leaves the workspace is gone from every list at once. When this person loses access, everything goes, and
  `Say::Lost` hands over the notes that weren't saved. Offer them for copying, once.
