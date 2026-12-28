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
| `vault` | The sign-ins in a computer's key store | Desktop |
| `shelf` | One account's `aulora-storage` in a thread of its own | Desktop |

The rules that every part keeps are in
[the plan](../../../docs/rust-redesign/desktop-client.md#rules-that-every-slice-keeps).
