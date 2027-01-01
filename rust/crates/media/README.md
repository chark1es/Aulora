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
| `transcriber` | What becomes of our own voice then. See [the stream](#the-voice-for-the-transcript) |
| `incoming`, `other_device` | Calls that ring, and the one on another device |
| `participants` | Sharers first, then cameras, then by when they came, with `speaking` |
| `media`, `transmitting` | What we have on, and whether the microphone is really sent |
| `problems` | What doesn't work while the call goes on. The engine clears them once they are solved |
| `quality`, `reduction` | Our own connection, and whether the camera was reduced for it. `UndoReduction` restores it, and `ReduceVideo(false)` keeps the engine from doing it |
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
  rule is about the sound for the transcriber, which always waits for `Stood`.

## The voice for the transcript

The engine sends the person's own microphone to the transcriber by itself. The app
only draws `transcriber`, and offers these:

- **`OptOut(transcript, true)`** keeps the person's voice out from that moment. They can
  say so before the notice has stood. It lasts until `OptOut(transcript, false)`, also
  after leaving and coming back. A new transcript has its own notice, and asks again.
- **`TranscribeAgain`** tries once more after `Stopped`.

| `transcriber` | What |
| --- | --- |
| `Off` | There is no transcript, or its notice hasn't stood yet |
| `KeptOut` | The person's choice, also if they made it on another device |
| `Connecting`, `Reconnecting` | They aren't written down yet. Only the last 2 seconds wait |
| `Ready` | What they say is sent while their microphone is on |
| `Stopped(why)` | Nothing is sent. `Elsewhere`: another of their devices sends it, and turning the microphone on takes it back. `NoModel`, `Rejected`, `Unreachable`: offer to try again. `Unsupported`: phones, where the system has the microphone |

**These are the rules, for whoever builds it again** (the web's engine needs the same).
[transcriber.rs](src/transcriber.rs) has them, and
[its tests](src/transcriber/tests.rs) run against a stand-in for the transcriber:

1. **When:** only if the notice has stood, the person doesn't keep out, and the call
   hears them too: not muted, not deafened, and with the key down for push-to-talk.
   Shared system sound is never sent.
2. **Muting counts at once.** What waits is thrown away, so nothing from before or
   during a mute is sent later. The connection may stay open. Someone who is muted
   needs none, so don't open one.
3. **Opening:** get a ticket for each connection, open the socket, and send
   `{"type":"auth","token":"…"}` first. Send sound only after `{"type":"ready"}`.
4. **Sound:** the processed microphone, as the call gets it, in 16 kHz mono, signed 16
   bits, little-endian. One binary frame is 100 ms, or 3,200 bytes.
5. **Nothing twice:** a frame leaves the queue once, whether it arrives or not. While
   there is no connection, keep only the newest 20 frames.
6. **Reconnecting** waits 1, 2, 4, 8, 16 and then 30 seconds, each cut by chance to
   between a half and all of it. After 8 failures in a row, stop. A connection that
   lasted 10 seconds forgives the failures before it.
7. **Opting out** closes the stream first and tells the server then, again and again
   until it has heard it. Opting in waits for the server's yes.
8. **At the end** throw away what waits, send `{"type":"end"}` and close.

| Closed with | Then |
| --- | --- |
| `1000` | Nobody spoke for a minute. Open again when they speak |
| `4410` | A newer connection of this person took over. **Never come back by yourself,** or the two throw each other out forever |
| `4411` | The transcript is over, or they aren't in the call. Never come back for this transcript |
| `4429` | Too many streams. Reconnect, but stop after the fifth |
| `4400`, `4503` | Rejected, or no speech model. Stop |
| Anything else | Reconnect |

## Pictures, sound and devices

- **Pictures** exist only for tiles that `Show` made visible. `ParticipantView::tile`
  gives the key, also for our own camera and share. Hold a frame only while it is on
  screen, because a tile has at most three buffers. `Show(tile, None)` stops
  receiving it.
- **Sound** is played by the engine, so there are no audio tracks to handle. `Volume`,
  `Mute`, `Deafen` and `Talk` (push-to-talk) change it. Levels move too often for the
  view: read `level` and `microphone_level` while drawing a meter.
- **When the system takes the sound,** such as for a phone call, send
  `Interrupted(true)`, and `false` when it gives it back. Nothing is sent or played
  meanwhile, others see the person as muted, and what they chose stays. Don't use `Mute`
  for that: someone who was muted before would be heard afterwards.
- **On phones** libwebrtc records by itself. The engine opens the microphone only once
  someone wants to be heard: not muted, and no notice pending. With push-to-talk it is open and
  silent until the key is down, or the first press would lose words. The system's dot shows it.
  So whoever joins muted is never asked for it, and can listen without it. Ask the system
  before the first `Mute(false)`, and don't send that if the person refuses. Once open it
  stays open for the call, and muting stops the track.
  It plays by itself too, and LiveKit's SDK has no way to make one person louder or quieter. So there `Volume` 0 stops
  the sound of a person, and any other number lets it through as it is.
- **Pictures on phones.** `Engine::draw(tile, sink)` gives each new picture of a visible tile to the app, as three
  planes in memory that is only there for that call. Copy them once: with `Planes::write_nv12` into a `CVPixelBuffer`,
  or into three textures on Android. Turn by `rotation` first, and mirror after that. Set the sink again in each call.
  Without one, the tile has BGRA in `Engine::picture`, as on a desktop.
- **A phone's camera and screen** are the app's. Give them to `phone::hosts_with`. A camera says in
  `I420Frame::rotation` how it is held and turns nothing itself. Android's screen comes as `Picture::Rgba`.
- **Microphones and speakers** are in `devices` during a call, or while
  `TestMicrophone(true)` runs a meter for the settings page, and `TestCamera(true)` shows people
  themselves before a call.
- **The camera is off when someone joins,** in a video call too. It goes on once they turn it on, or if they have set
  `join_with_camera`, which is off at first and counts for every call. `Camera` right after `Join` says it for one call.
- **Backgrounds** run on computers. The app keeps a person's own picture, and gives it to `video::covers::Own`. One that can't keep up, at more than 100 ms for a picture, turns the camera off with
  `Problem::BackgroundTooSlow`. No picture leaves without its cover, not even then, and turning the camera on tries again.
- **Whoever hid their background in 1.x** must not show their room without a word, and phones have no effects yet. The
  camera there never goes on by itself, whatever `join_with_camera` says. Turned on, it stays off with
  `Problem::BackgroundUnavailable`. Say what that means and ask. After a yes, set `background_shown`, keep it with the
  other settings, and turn the camera on again. Leave `background_effect` as it is, for the day when effects arrive there.
- **What 1.9.2 left:** `Settings::from_1x` reads the choices for calls from `migration/v1/choices.json`, if that
  file is there. If it can't be read, that counts as a hidden background. `aulora-from-1x` reads the file on a
  computer, so there it is `Settings::from_1x_voice` with the part for calls.
- **Cameras and shareable screens** come from `hosts.camera.devices()` and
  `hosts.share.sources()`. Call both on a blocking thread, since they can take
  seconds. macOS needs `hosts.share.permission(true)` first, and `open_settings` if
  that was refused. On Wayland there is one source, the system's own picker. Ask about
  the sound before `Share(SystemPicker)`, because nobody can change it while the system
  asks. The engine announces that share, and starts its sound, with the first picture.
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
| `media` | `calls.set_media` |
| `share` | `calls.share`. `Shares` is true, `Over` is false, `Taken` is `SeatTaken`, `Gone` is `Ended`, and a denied request is `Forbidden` |
| `audio_ticket` | The query `transcripts.ticket`. `url` is the site's address with `wss://` and `transcripts::SOCKET`. A denied request is `Forbidden`. A conflict and not found are `Ended` |
| `opt_out` | `transcripts.opt_out`. Not found is `Ended` |
| `events` | The stream `calls`. For its snapshot and the event `calls`, send `Reset` and then each call. For the event `call`, send `Call` or `Gone` |

- No answer from the server is always `Unreachable`, which the engine tries again.
- `Call.room` is `room_generation`. Times are the server's, in milliseconds. When it grows, the call
  has moved to shut someone out, who can still be in the old room. The engine leaves that one at
  once and connects with a new grant. A share ends with it, and says why.
- `Participant.share` is the newest share that our seat began, by the name that the engine gave it. If that is
  the one that runs here and somebody else is the `sharer`, or nobody, they took over, also if no call ever
  named us. The engine says a share again until there is an answer. That takes the screen from nobody, because
  one that is over never begins again on the server.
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
- If the app's own crates bring rustls with another provider than `ring`, install one
  with `CryptoProvider::install_default` at the start. Otherwise rustls can't choose,
  and connecting to a call or the transcriber panics.
- On Android and iOS, call [`livekit::trust::trust`](src/livekit/trust.rs) before the first call,
  with the judge that the app's own connection has. LiveKit's SDK finds no certificate authorities
  there, and refuses every `wss` address without it.
- On Linux it needs clang 21 or later, in `CC` and `CXX`. Ubuntu 24.04 has 18.
- [webrtc.py](webrtc.py) downloads libwebrtc and checks its digest. Set
  `LK_CUSTOM_WEBRTC` to the directory that it prints.
- [synthetic.rs](src/synthetic.rs) has devices that aren't there, for tests, and
  [m0e](../../m0e/README.md) makes real calls with them.
