# Calls on a computer

`aulora-calls` joins [the call engine](../media/README.md) to the accounts that are signed in. It has no views,
and it doesn't know what draws them.

| Module | What it does |
| --- | --- |
| `calls` | `Calls`: the one engine of an app, for whichever account is in a call, and the live calls of all accounts |
| `control` | The engine's side of the server. Each request becomes an `Order` for the thread that has the accounts |
| `exchange` | One account: follows its stream `calls`, sends what the engine asks for, and finds who waits for an answer |
| `convert` | The server's types to the engine's, and its refusals |

**Nothing here waits.** The engine and the network have threads of their own. An app does this:

```rust
let mut calls = Calls::new(client, Some(hosts), wake);
// Whenever an account said something, and after someone signed in or out:
let next = calls.told(&told, accounts, now); // or calls.follow_accounts(accounts, now)
// Soon after `wake`, which any thread can call:
let next = calls.work(accounts, now);
// What someone does. It fails if they are in a call with another account.
calls.send(number, Command::Join(target))?;
```

- **The answers of these are `Do`s** for the network, as those of `Accounts`.
- **The engine starts with the first command** for an account, and goes once nothing of a call is left to show.
- **`hosts` is `None`** in a build without LiveKit. `send` then says `NoEngine`.
- **After each new connection** the stream starts from a fresh snapshot, because a server that got calls in the
  meantime has no event about that.
- **An installation has an ID,** `client`, that stays the same between starts. The server knows by it which seat is
  this app's.

The library compiles the engine without its features, so it needs neither libwebrtc nor devices, and neither do its
tests.
