# Accounts on a device

`aulora-account` holds what phones and the desktop share about the people who are signed in: several
servers and accounts at once, signing in and out, the lists of a workspace, and one sealed store for each
account. It has no views. [The plan](../../../docs/rust-redesign/desktop-client.md) says what builds on it.

**Owner:** the desktop worker. The Android worker moves the shared parts of the phone's client in here
first. Add only what both need. What one app alone uses stays in that app.

| Module | What it does | Written by |
| --- | --- | --- |
| `account`, `lists`, `enter`, `client` | Decide what to do, from what happened. No thread, clock, file or network, so all of it runs in tests | Moved from `apps/mobile-android/src/client` |
| `net` | Requests and the live connection. Whom to trust is a parameter | Moved from `apps/mobile-android/src/net/server.rs` |
| `thread` | The network's own thread: it carries out every `Do` but `Browse`, and wakes the main thread when something happened. The app passes in its `Vault` and its `Trust` | iOS, after Android's `net/mod.rs` |
| `desk` | `Desk`: all of it together for an app on a computer. It uses the three below and `thread` | Desktop |
| `hands` | `thread` for a computer, whose key store has a thread of its own: it can wait for a person | Desktop |
| `vault` | The sign-ins in a computer's key store | Desktop |
| `shelf` | One account's `aulora-storage` in a thread of its own | Desktop |

`Accounts` does nothing by itself. An app tells it what happened, and carries out the answer in order:

```rust
let (mut accounts, first) = Accounts::new(device, chance);
// `first` asks for the saved sign-ins. Do that, and say what came of it:
let next = accounts.handle(Event::Recalled(saved), now);
// After each call, see whether to go elsewhere or to say something:
for told in accounts.told() {}
```

For everything beyond the lists, an app uses an account's connection through these:

| | |
| --- | --- |
| `follow(number, stream, from, now)`, `unfollow` | A stream, as `Told::News`. Readers of one stream share it |
| `signal` | Typing and the like, which nobody keeps |
| `shown(false)` | No window is shown. Streams rest, but not the account's own, and not `calls` for an app that follows it: they ring, and one can be running. So a phone that follows it has to give it back by itself when it may rest |
| `ask(number, &query)` | One question. `Told::Answer` brings the answer, or why there is none |
| `change(number, &command, now)` | A change, sent again until there is an answer. Lost if the app ends. If it makes something, such as a channel, and there was no clear answer, the same one within an hour has the same ID, so the server makes it once |
| `once`, `run` | A change that may happen only once and has to outlast the app. Write the `Once` down with its form before `run`, and run the same one again until the answer isn't `is_unclear` |
| `transmit`, `check` | An operation that the app keeps itself, for an outbox. It left if they return anything |

While nobody is signed in, the app calls `begin` to add a workspace. It turns its fields and buttons into
an `Act`, and draws the step that `enter` returns. `net::Server` carries out `Do::Check`, `Do::Send`,
`Do::Put`, `Do::Fetch` and `Do::Open`. A part of a file may take as long as it needs, but not stand still.
An app gives `Server` a `Trust`, which has to be as strict as the system.

## On a computer

`Desk` is told where files go, which key store there is and whom to trust. It answers each call with a
`Step`: what was told, and a page to open. What other threads bring comes through its callback as `Happened`,
from any thread. Hand it to the thread that has the `Desk`, and there to `Desk::handle`.

- **A server that never stops sending** must not take the app away from the others. `Desk::handle` takes at most 32
  events at once. If there are more, `Step::more` says so: give the windows a moment before the next one. Whatever else
  waits, such as signing out, comes before the rest. If more than 64 MiB of one connection wait for the app, that
  connection ends, and the next one goes on from the last event that the app has seen. That limit holds on phones too,
  but `Net::events` still hands them everything at once.
- **Sign-ins** have an entry each in the key store, because Windows takes 2,560 bytes for one. One more entry
  lists them, and names an entry before it is written. A file without content, `signed-in`, says that there is
  something in the key store. So a computer without one never waits for it, and someone there stays signed in
  until the app ends.
  An app beside another one of the same person has no folder. It leaves the key store alone, or it would write over the
  list of the other one.
- **Signing out holds for good.** `Left` writes down which session is over before the key store hears of it. A key store
  that doesn't answer, or an end of the app in the middle, brings nobody back: the next start leaves those sign-ins out,
  and tries to delete them again. If it can't read who has left, it opens nobody's. If neither the mark nor the deletion
  works, `Told::Undeleted` says so, and it is tried again every two seconds. Before an app ends, it waits for
  `Desk::finish`, so that one of both is sure and the server hears of it too.
- **Nobody seems to have left before that is true.** `Accounts::leave` keeps the account in the list, and
  `Account::is_leaving` until the mark or the deletion is sure. Show that. Then `Accounts::parted` names it, and
  `Accounts::sign_out` ends the session and says `Told::Left`. `Desk` does the last two by itself.
- **Nothing is sent once somebody has agreed to leave.** `Accounts::leave` ends the connection at once, and nothing can
  be asked or changed for that account any more, however long the device takes to forget the sign-in. What still waits
  in the connection doesn't leave either.
- **Nothing that draws waits for the disk.** All of these marks go through `Notes`, one thread that keeps their order.
  Give the same one to `Net::noting` and to an app's own stores.
- **An app that has to look first** whether they have agreed to all that is lost calls `Desk::hold` at the yes. Then
  nothing begins to leave for the account, until `Desk::sign_out` drops it or `Desk::release` goes on. That is also so
  for changes that its connection has already: `Net::hold` counts at once, and each frame looks at it right before it
  goes. Whatever the system has taken by then can't come back, and neither can a request that isn't a change on the
  connection, such as a part of a file.
- **Whoever signs in again during that look** waits for what comes of it, because a new sign-in goes on with everything
  that the old one hasn't sent. `Told::SignedIn` comes right after `Desk::release`, or after `Told::Left` and with
  nothing of it.
- **Whoever signs in again while they leave** has left first: `Told::Left` comes before `Told::SignedIn`, and the new
  sign-in gets a new store. The old one is marked, so the next start would delete whatever they had written there since.
- **A second process of the app** can read the key store too, such as the one for pushes on an iPhone. `Here` is a
  folder that both can reach, with an empty file for each session that is signed in. `Left::telling` keeps it as it is,
  before the key store hears of a change. `Here::only` leaves out everybody who isn't in there, and that is everybody
  if the folder can't be read.
- **Stores** belong to an address and a person, not to an account's number, which is new with each sign-in. If
  an account lapses, its store stays. If someone signs out, `Desk::sign_out` ends the connection, forgets the sign-in,
  blocks the store, tells the server, and deletes the key and the data, in that order. A mark is on the disk before
  the sign-in is forgotten, so the next start finishes this if the app ends meanwhile.
- **A store can be in memory,** if the system refuses its key or its file. `Desk::is_lasting` says so. What somebody
  has written goes with the app then, so it asks before it ends. `Store::risks` says what that is.
- **What a store has to know** of a connection, such as that access to a stream is gone, it gets from
  `aulora_conversation::Talks`. So an app has one of those for each account.
- **Deleting the account** is a command like any other: `Accounts::change` with `DeleteAccount`. The account then
  leaves by itself, and `Told::Left` says why. If the session ends before the answer, nobody knows how it went, and
  everything goes from this device too. A mark in the saved sign-in keeps that over a restart, until the server
  refuses, or shows in any other way that the session is still good. If an answer leaves it open, the account asks.
- **A session that is over** has one of two ends. If the server says `Ended`, somebody signed this device out from
  elsewhere, or the account is deleted or has no place any more. Then it leaves with `Told::Left`, and everything of it
  goes, as with every `Told::Left`. An app that has stores of its own clears them then. After a new password, after a
  long time, or if the server gives no reason, it is `Told::Lapsed`: the account stays in the list with an
  `Account::lapse`, without a connection and with empty lists, and its drafts stay sealed. Offer
  `Accounts::begin_again`, and `Accounts::leave` to remove it. It keeps its token to ask, whenever the app is
  shown, whether it is gone for good meanwhile.
- **A store that can't be opened** stays as it is, and one in memory takes its place. Signing out deletes both.

The feature `fixtures` has made-up answers of a server for the tests of apps. `device` is on by default and
has everything that needs a network, a thread or a key store: `net`, `thread`, `desk`, `hands`, `vault` and
`shelf`. Without it the crate builds for a browser, whose client has its own of each and uses only the types.

The rules that every part keeps are in
[the plan](../../../docs/rust-redesign/desktop-client.md#rules-that-every-slice-keeps).
