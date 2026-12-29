# Calls, for the desktop and the phones

`aulora-calls` joins [the call engine](../media/README.md) to the accounts that are signed in. It has no views,
and it doesn't know what draws them.

| Module | What it does |
| --- | --- |
| `calls` | `Calls`: the one engine of an app, for whichever account is in a call, and the live calls of all accounts |
| `control` | The engine's side of the server. Each request becomes an `Order` for the thread that has the accounts |
| `exchange` | One account: follows its stream `calls`, sends what the engine asks for, and finds who waits for an answer |
| `convert` | The server's types to the engine's, and its refusals |
| `fixtures` | A room and devices for the tests of apps, behind the feature of that name |
| `words` | What to say about a call, a refusal, an end and a transcript. Don't write others |

**Nothing here waits.** The engine and the network have threads of their own. An app does this:

```rust
let mut calls = Calls::new(client, Some(hosts), wake);
// Whenever an account said something, and after someone signed in or out:
let next = calls.told(&told, accounts, now); // or calls.follow_accounts(accounts, now)
// Soon after `wake`, which any thread can call:
let next = calls.work(accounts, now);
// What someone does. It fails if they are in a call with another account.
calls.send(number, Command::Join(target))?;
// After they agreed to leave that one:
calls.switch(number, target, accounts)?;
```

- **The answers of these are `Do`s** for the network, as those of `Accounts`.
- **A planned meeting** is a target too, `JoinTarget::Meeting`. If the answer is `Refusal::InUse`, ask with
  `words::in_use`, and join its `again` after a yes. Waiting at a door and knocking belong to the meeting's page.
- **Ringing** needs no engine. `ringing` has every call that rings now, for all accounts, and `decline` works during
  another call too. Look again every second, because a call stops ringing without a word from the server.
- **Whether it may be heard** says `is_loud`, by the person's levels, mutes and Do Not Disturb. If the server
  doesn't answer within 3 seconds, what it said before counts, and a call is heard if it never did. The engine has a
  ringtone, `aulora_media::audio::Ringing`, for apps whose system brings none.
- **Settings** go through `set_settings`, so that the next engine has them too.
- **Muting or removing someone else** isn't the engine's: `change` sends the command, and `take_refused` says once why
  it didn't work.
- **Pictures** are the engine's: `on_picture` says which tile has a new one, and `Engine::picture` has it.
- **The engine starts with the first command** for an account, and goes once nothing of a call is left to show.
- **`hosts` is `None`** in a build without LiveKit. `send` then says `NoEngine`.
- **After each new connection** the stream starts from a fresh snapshot, because a server that got calls in the
  meantime has no event about that.
- **Why a server has no calls** comes from `Exchange::service`, with the sentence for it.
- **`Mute` and `Deafen` count from `Join` on,** also before the server has answered. Without them, `join_muted`
  decides.
- **The notice about a transcript** is `words::TRANSCRIBED` with `own_voice` and `unheard`. Draw all of it, then send
  `NoticeShown`. Another transcript can begin while the same words stand there, and needs its own `NoticeShown`: send
  it whenever its `notice` is `Missing` and the words are on screen.
- **On phones** `hosts` is `aulora_media::phone::hosts`. Send `Command::Settings` before the first `Join`, with
  `join_muted` if the person hasn't allowed the microphone. [The engine's README](../media/README.md) says when it
  opens, and what to do about interruptions.
- **An installation has an ID,** `client`, that stays the same between starts. The server knows by it which seat is
  this app's.

## The build with LiveKit

`aulora-desktop` has the feature `calls`, which adds LiveKit and the devices. Without it everything is there but
the engine, and the app says that it can't make calls. The usual build and `quick` leave it out, because it links a
libwebrtc of 110 to 270 MB. The job `with-calls` in
[rust-shell.yml](../../../.github/workflows/rust-shell.yml) builds and tests it, and has what it takes: clang 21 on
Linux, two link arguments, and `LK_CUSTOM_WEBRTC` from [webrtc.py](../media/webrtc.py).

Its 141 packages are in [the engine's inventory](../media/licenses/inventory.toml) and not in the desktop's, and
`cargo xtask license-drift` reads both. The licences that the app shows have them, and also those of the libraries
in libwebrtc: see [the notices](../../licenses/notices/README.md). They are those of
[the build without H.264](../media/webrtc-without-h264.md#publish-it), which the packages and the tests take as soon as
its digests are in that inventory. Until then the tests link LiveKit's, which has FFmpeg in it and may not be given to
anyone.

The library compiles the engine without its features, so it needs neither libwebrtc nor devices, and neither do its
tests.
