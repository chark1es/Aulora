# Accounts on a device

`aulora-account` holds what phones and the desktop share about the people who are signed in: several
servers and accounts at once, signing in and out, the lists of a workspace, and one sealed store for each
account. It has no views. The plan for the desktop client, `docs/rust-redesign/desktop-client.md`, says
what builds on it.

**Owner:** the desktop worker. The Android worker moves the shared parts of the phone's client in here
first. Add only what both need. What one app alone uses stays in that app.

| Module | What it does | Written by |
| --- | --- | --- |
| `account`, `lists`, `enter`, `client` | Decide what to do, from what happened. No thread, clock, file or network, so all of it runs in tests | Moved from `apps/mobile-android/src/client` |
| `net` | Requests and the live connection. Whom to trust is a parameter | Moved from `apps/mobile-android/src/net/server.rs` |
| `thread` | The network's own thread: it carries out every `Do` but `Browse`, and wakes the main thread when something happened. The app passes in its `Vault` and its `Trust`. Both phones use it | iOS, after Android's `net/mod.rs` |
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
| `ask(number, &query)` | One question. `Told::Answer` brings the answer, or why there is none |
| `change(number, &command, now)` | A change, sent again until there is an answer. Lost if the app ends |
| `transmit`, `check` | An operation that the app keeps itself, for an outbox. It left if they return anything |

While nobody is signed in, the app calls `begin` to add a workspace. It turns its fields and buttons into
an `Act`, and draws the step that `enter` returns. `net::Server` carries out `Do::Check`, `Do::Send` and
`Do::Open`. An app gives it a `Trust`, which has to be as strict as the system.

The feature `fixtures` has made-up answers of a server for the tests of apps.

The rules that every part keeps are in the same plan, under “Rules that every slice keeps”.
