# Call engine

One engine owns an account's calls: the session, the connection to LiveKit, the
devices, and all sound. It has no user interface. A window sends `Command`s, reads a
`CallView`, and draws the pictures and levels that the engine hands out. Everything
below is in [engine.rs](src/engine.rs). [Inside the engine](internals.md) has the
rest, with what this build leaves out and what may not be distributed yet.

```rust
let hosts = desktop::hosts(control); // Arc<dyn CallControl>, see below
let engine = Engine::start(hosts.clone(), user, client, settings, redraw);
engine.send(Command::Join(channel_call(channel, CallKind::Voice)));
let mut view = engine.view(); // a watch channel: read it, or await a change
engine.send(Command::Show(tile.clone(), Some((640, 360)))); // physical pixels
let picture = engine.picture(&tile); // the newest BGRA frame, or None
```

- `Engine` is cheap to clone, and every pane shares one. Joining the call that it is
  in does nothing. **Dropping the last clone leaves the call.**
- Start it inside a Tokio runtime. When the app quits, drop the engine, give the
  runtime a moment for the leave, and end it with `shutdown_timeout`. A system
  question about the camera can hold a blocking thread for two minutes.
- `redraw` is told which tile has a new picture, on a media thread. It should only
  ask the window to draw.

## State

`CallView` changes only when something in it does.

| Field | What |
| --- | --- |
| `phase` | `Idle`, `Joining`, `Connecting`, `Connected`, `Resuming`, `Restarting` |
| `notice` | Why the call ended by itself: `Alone`, `Closed`, `Unanswered`, `Removed`, `Displaced`, `Lost`, `Unavailable`. Leaving has none |
| `refusal`, `elsewhere` | Why a join failed, and "switch to this device?", which `TakeOver` answers |
| `put_out` | With `Removed`, or a join that is `Forbidden`: whether a moderator or a meeting did it, and who can let the person in. It can come a moment later. If `ask` is empty, it is up to moderators |
| `transcription` | The call is being transcribed. See [the notice](#the-notice-about-a-transcript) |
| `incoming`, `other_device` | Calls that ring, and the one on another device |
| `participants` | Sharers first, then cameras, then by when they came, with `speaking` |
| `media`, `transmitting` | What we have on, and whether the microphone is really sent |
| `problems` | What doesn't work while the call goes on. The engine clears them once they are solved |
| `quality`, `reduction` | Our own connection, and whether the camera was reduced for it. `UndoReduction` restores it |
| `alone_seconds` | The last minute of a call that we are alone in. `Stay` restarts it |

`Problem::NotPermitted(source)` also comes in the middle of a call, when a moderator
takes the microphone away or a role changes. The device closes then. When the right
returns, the microphone is sent again, but muted.

## The notice about a transcript

**Show the notice for as long as `transcription` is there.** When its `notice` is
`Missing`, draw it, and then send `NoticeShown(transcript, true)`. Send `false` if it
goes away again, for example with its window.

| `notice` | What |
| --- | --- |
| `Missing` | The app hasn't said that the notice is on screen |
| `Showing` | It is, but not for 3 seconds yet. Taken away now, it starts over |
| `Stood` | The person had the time to read it. This stays until they leave |

- **Coming into a call that is transcribed,** also again: `holds_sound` is set, and
  neither the microphone nor the system's sound is heard until the notice has stood.
  Without `NoticeShown` that is never, so say why nobody hears them. They hear the
  others, and the camera and the picture of a share go out.
- **When a transcript starts in the middle of a call,** the call goes on. The server's
  rule is about the sound for the transcriber.
- **Whatever sends sound to the transcriber has to wait for `Stood`.** The engine
  doesn't do that yet, so nothing that is said here gets into a transcript.

## Pictures, sound and devices

- **Pictures** exist only for tiles that `Show` made visible. `ParticipantView::tile`
  gives the key, also for our own camera and share. Hold a frame only while it is on
  screen, because a tile has at most three buffers. `Show(tile, None)` stops
  receiving it.
- **Sound** is played by the engine, so there are no audio tracks to handle. `Volume`,
  `Mute`, `Deafen` and `Talk` (push-to-talk) change it. Levels move too often for the
  view: read `level` and `microphone_level` while drawing a meter.
- **Microphones and speakers** are in `devices` during a call, or while
  `TestMicrophone(true)` runs a meter for the settings page.
- **Cameras and shareable screens** come from `hosts.camera.devices()` and
  `hosts.share.sources()`. Call both on a blocking thread, since they can take
  seconds. macOS needs `hosts.share.permission(true)` first, and `open_settings` if
  that was refused. On Wayland there is one source, the system's own picker.
- **Settings** has the names and values that 1.x stored. `Settings` applies changes
  without restarting what didn't change.

## The same names on the web

[The web's engine](https://github.com/chark1es/Aulora/pull/228) uses the same words where
they mean the same: `connecting`, `connected`, `resuming`, `restarting`, `removed`,
`displaced`, `closed`, `lost`, and the sources `microphone`, `camera`, `share` and
`share-sound`. Three things differ:

- The web's `left` is no notice here, and its `refused` is `Removed` or `Unavailable`.
- The web passes on LiveKit's quality for each person. Here `quality` is only our own
  connection, measured by loss and round trip.
- The web's page opens devices and gets a stream for each picture. Here the engine
  opens them and hands out frames.

## Connecting it to the server

The app implements [`CallControl`](src/control.rs) with the
[calls API](../api/src/calls.rs). `client` is the ID of this installation, which stays
the same between starts.

| Method | On the server |
| --- | --- |
| `join` | `calls.start` for a channel, `calls.join` for a call, both with `decodes`. `Off` is `Unavailable`, and a denied request is `Forbidden` |
| `grant` | The query `calls.grant`, with `calls.relay` for `relays`. `Taken` is `SeatTaken`, `Gone` is `Forbidden`, `Off` is `Unavailable` |
| `leave`, `decline`, `stay` | `calls.leave`, `calls.decline`, `calls.stay` |
| `end` | `calls.end` |
| `connected` | `calls.report`. The engine calls it only while the server asks |
| `media` | `calls.set_media` with all four fields |
| `events` | The stream `calls`. For its snapshot and the event `calls`, send `Reset` and then each call. For the event `call`, send `Call` or `Gone` |

- No answer from the server is always `Unreachable`, which the engine tries again.
- `Call.room` is `room_generation`. Times are the server's, in milliseconds.
- `Call.codecs` is what everyone in the call can show, and a share uses nothing else.
  Leave out names that the engine doesn't have.
- `Participant.identity` is who a seat is in LiveKit. **Pass it on as it is.** Nobody
  is heard whose identity isn't in the newest call.
- `Call.transcript` and `Call.put_out` go into the fields of the same names. A server
  without them has neither.
- A server from before `codecs` and `identity` has the function `calls::identity` for the
  second, and only VP8 for the first.
- Nothing here logs a token. Install the app's logger as `logging::Quiet(logger)`: it
  also cuts tokens and passwords out of what LiveKit's SDK says.

## Building an app with it

- The crate is [a workspace of its own](internals.md#a-workspace-of-its-own). An app
  that links it needs the link arguments in [.cargo/config.toml](.cargo/config.toml)
  in its own workspace.
- On Linux it needs clang 21 or later, in `CC` and `CXX`. Ubuntu 24.04 has 18.
- [webrtc.py](webrtc.py) downloads libwebrtc and checks its digest. Set
  `LK_CUSTOM_WEBRTC` to the directory that it prints.
- [synthetic.rs](src/synthetic.rs) has devices that aren't there, for tests, and
  [m0e](../../m0e/README.md) makes real calls with them.
