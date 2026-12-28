# Call engine

One engine owns an account's calls across every pane. It has no user interface:
the window sends [`Command`](src/engine.rs)s, reads a `CallView` and draws the
pictures and levels that the engine hands out.

| Part | Where |
| --- | --- |
| Session state machine, without a network or a clock | [session.rs](src/session.rs) |
| What the engine needs from the server | [control.rs](src/control.rs) |
| Driver: devices, publishing, reconnects, view | [engine.rs](src/engine.rs) |
| Sound: gate, gain, suppression, mixing, hot-plug | [audio/](src/audio/mod.rs) |
| Pictures: tiles, encodings, conversion, backgrounds | [video/](src/video/mod.rs) |
| Sharing rules and the call window's geometry | [share.rs](src/share.rs), [pip.rs](src/pip.rs) |
| LiveKit and libwebrtc | [livekit.rs](src/livekit.rs) |
| macOS, Windows and Linux devices | [desktop/](src/desktop/mod.rs) |
| Foreground sound on phones | [phone.rs](src/phone.rs) |
| Devices that aren't there, for tests | [synthetic.rs](src/synthetic.rs) |

## A workspace of its own

The LiveKit SDK links a prebuilt libwebrtc of 110 to 270 MB and compiles C++
against it. Every other package would wait for that, so this crate and
[`rust/m0e`](../../m0e/README.md) have their own lockfile, inventory and
[CI workflow](../../../.github/workflows/rust-media.yml), as `rust/files` does.
`rust/Cargo.toml` excludes the crate by name.

An application that links this crate needs the link arguments in
[.cargo/config.toml](.cargo/config.toml), because Cargo reads them from the
workspace it builds.

On Linux the C++ part needs clang 21 or later, because the archive brings its own
libc++. Set `CC` and `CXX` to it. Ubuntu 24.04 has only clang 18.

[webrtc.py](webrtc.py) downloads libwebrtc and checks its digest. The SDK's build
script would fetch the same file without checking it. Set `LK_CUSTOM_WEBRTC` to
the directory that it prints.

## Use

```rust
let engine = Engine::start(desktop::hosts(control), user, client, settings, redraw);
engine.send(Command::Join(channel_call(channel, CallKind::Voice)));
let mut view = engine.view(); // a watch channel: await a change or just read it
engine.send(Command::Show(tile.clone(), Some((640, 360)))); // physical pixels
let picture = engine.picture(&tile); // the newest BGRA frame, or None
```

- `Engine` is cheap to clone. Joining the call it is in does nothing, so a second
  pane can't open a second microphone. Dropping the last clone leaves the call.
- `redraw` runs on a media thread. It should only ask the window to draw.
- Hold a picture only while it is on screen. A tile owns at most three buffers.
- Levels change too often for the view. Read `level` and `microphone_level` while
  drawing a meter.

## The server's side

[`CallControl`](src/control.rs) is the exact interface. This is a proposal for
the calls domain, which another package builds. All requests are authenticated
and authorized again each time, and carry the client's id.

| Method | Request | Answer |
| --- | --- | --- |
| `join` | `POST /v1/calls/join` with a call, or a channel, kind and people to ring, `takeover` and `decodes` | the call, the seat's generation and a grant |
| `grant` | `POST /v1/calls/{call}/grant` with `seat` | a new grant |
| `leave` | `POST /v1/calls/{call}/leave` with `seat` | nothing. Does nothing for an old seat |
| `heartbeat` | `POST /v1/calls/{call}/heartbeat` with `seat`, every 15 s | nothing |
| `stay` | `POST /v1/calls/{call}/stay` with `seat` | nothing |
| `media` | `PUT /v1/calls/{call}/media` with `seat` and four flags | nothing |
| `end`, `decline` | `POST /v1/calls/{call}/end`, `…/decline` | nothing |
| `events` | the account's stream: `CallSnapshot` for each visible call, and a reset | |

Refusals are `elsewhere` (with the call and channel), `seat_taken`, `forbidden`,
`ended`, `full` and `unavailable`. Anything else counts as unreachable and is
tried again.

The engine depends on these rules:

1. **Seats.** A member has one seat. Each `join` raises its generation, also when
   the same client joins again. A request that names an older generation changes
   nothing.
2. **Identity.** The LiveKit identity is `<user>#<generation>`. The engine plays
   media only from identities in the newest roster, so a stale token that still
   works is never heard or seen by others.
3. **Snapshots** replace each other by a `version` that only grows. `client` is
   filled in only on the viewer's own row.
4. **Grants** last ten minutes at most, name the seat and room generation, and
   allow only the sources that the member may publish. `expires_at` and
   `server_now` use the server's clock.
5. **Removal and takeover** store the change first, publish the snapshot, then
   [remove and revoke](#what-the-server-sets).
6. **Decoding.** `join` carries `decodes`, the video codecs that the client can
   show, from `vp8`, `vp9`, `av1` and `h264`. Every participant's row in the
   snapshot repeats it, for all viewers. A sharer moves to VP8 as soon as one row
   lacks its codec or has no list, so a missing list costs sharpness but never the
   picture. Browsers take it from `RTCRtpReceiver.getCapabilities('video')`,
   leaving out VP9 on Safari before 16 and AV1 on every Safari, as LiveKit's
   browser SDK does.
7. **Strict exclusion:** raise `room_generation` in the snapshot. Clients fetch a
   grant for the new room and move. The old connection lasts until the new one is
   up, so delete the old room afterwards.
8. **No LiveKit:** refuse `join` and `grant` with `unavailable`.

### What the server sets

In each token (`video` grants, at most ten minutes from `nbf` to `exp`):

| Claim | Value |
| --- | --- |
| `sub` | `<user>#<generation>` |
| `nbf` | now, in Unix seconds. Revocation compares with it |
| `video.roomJoin`, `video.room` | `true`, and the room of this room generation |
| `video.canPublishSources` | what the member may send: `microphone`, `camera`, `screen_share`, `screen_share_audio` |
| `video.canSubscribe` | `true` |
| `video.canPublishData` | `false` |

On removal, lost access and takeover, `RoomService.RemoveParticipant`:

| Field | Value |
| --- | --- |
| `room` | the call's current room |
| `identity` | `<user>#<generation>` of the old seat |
| `revoke_token_ts` | **now + 1, in Unix seconds**. LiveKit refuses tokens whose `nbf` is earlier than this, so without the extra second one from the same second would still work. It rejects a value more than 60 seconds from its own clock, so keep the two in step |

Always send `revoke_token_ts`. Without it LiveKit uses one minute ago, and a token
from the last minute keeps working. The comment in LiveKit's Rust SDK says
milliseconds, but the server reads seconds.

### What the installer sets

In LiveKit's configuration file. These were checked against LiveKit 1.14.1:

```yaml
token_revocation:
  # Off by default. Without it RemoveParticipant ejects a member, but their last
  # token lets them back in until it expires.
  enabled: true
  # How long LiveKit remembers a removal. It has to be longer than the ten minutes
  # that our tokens, and those that LiveKit refreshes itself, are valid.
  ttl: 11m10s
room:
  # Everything but H.264, H.265 and the two telephone codecs. A client without
  # H.264 couldn't show it, so nobody may send it. LiveKit moves anyone who asks for
  # another video codec to the first one here, so VP8 has to stay first.
  enabled_codecs:
    - mime: audio/opus
    - mime: audio/red
    - mime: video/vp8
    - mime: video/vp9
    - mime: video/av1
    - mime: video/rtx
turn:
  # Only if the server's media address is private, as on a home or office network.
  # LiveKit's TURN refuses private addresses, so a relayed call would get an address
  # but no media. List that one address, never a whole network: the relay could then
  # reach other machines.
  allow_restricted_peer_cidrs: ["192.168.1.20/32"]
```

The list replaces LiveKit's own, so leaving out `video/rtx` would also turn off the
repair of lost video. [m0e's configuration](../../m0e/livekit.yaml) uses the same
values, and CI's live call depends on them.

## Enhanced noise suppression

It is RNNoise, as in 1.x, with the same place in the chain: before the noise gate,
and instead of the standard suppressor. nnnoiseless wants 48 kHz frames of 480
samples in the range of 16-bit integers, and its first frame is a fade-in, which we
replace with silence.

These numbers come from a port of nnnoiseless 0.5.2 to numpy, which matches the
library's own reference recording, and from the WebAssembly module that 1.x ships.
Both got the same samples. CI tests the *hiss* rows for the pauses in the crate
itself. *Flat* noise reaches 24 kHz. *Hiss* falls off from about 5 kHz.

| Noise | Level | In the pauses of a voice, 2.0 and 1.x | Seconds to lose 20 dB if nobody speaks, 2.0 without its warm-up and 1.x |
| --- | --- | --- | --- |
| Flat | -60 dBFS | -40 and -38 dB | 3 and 2 |
| Flat | -50 dBFS | -34 and -34 dB | over 15 and 6 |
| Flat | -40 dBFS | -31 and -31 dB | 14 and over 15 |
| Hiss | -60 dBFS | -41 and -39 dB | 2 and 2 |
| Hiss | -50 dBFS | -29 and -29 dB | 11 and 3 |
| Hiss | -40 dBFS | -28 and -27 dB | 2 and 6 |

- The voice, at -26 dBFS, changes by 0.2 dB at most.
- The network needs a voice, or some seconds, to tell steady hiss from sound that
  matters. Until then it removes only a few dB. Once someone has spoken, hiss stays
  about 40 dB down, and the noise gate then closes on it.
- Without help both versions start slowly. Which one is faster differs from noise to
  noise.
- 2.0 therefore warms the network up once, with half a second of overtones made in
  code, and every new suppressor starts from a copy. Nothing of it is heard. CI
  checks that hiss is down 20 dB by the second second when nobody speaks, and that a
  voice comes through from its first frame.

## Logs

A client installs its logger as `logging::Quiet(logger)`, which passes only
warnings and errors from libwebrtc. A program has one logger and chooses it itself,
so the engine can't do this alone.

## Behavior worth knowing

- On X11 the engine replaces Xlib's error handler, which ends the process, unless
  the app has set one. libwebrtc lets errors reach it, for example when a window
  closes while the picker lists windows. Without a window manager the picker returns
  an error with a reason.
- After a lost connection the SDK repairs what it can. When it gives up, the
  engine asks the server for a new grant, at once and then after 1, 2, 4 and 8
  seconds, for a minute. It never goes back in with a token it already had.
- A join that the server doesn't answer within 20 seconds ends as `Unreachable`.
  If the seat still arrives later, the engine gives it back.
- One attempt to connect lasts 20 seconds at most, and so does asking for a new
  grant. A failed one shows as `Problem::Connection` in the view until the call is
  live. The phase stays `Connecting` or `Reconnecting`, because the engine goes on
  trying. After a minute it stops with `Notice::ConnectionLost`.
- Muting stops the track. Push-to-talk sends silence between words, which costs
  almost nothing and starts without a delay.
- Three poor samples in a row (about nine seconds) halve the camera, and three
  more turn it off. It never steps up by itself. *Undo* restores it and stops
  this for the call.
- Cameras are always VP8. Shares are VP9, or AV1 or H.264 by setting, as long as
  everyone in the call can show that. Otherwise they are VP8, also when someone
  joins in the middle: the picture stops for a moment, but the capture goes on. A
  share that moved to VP8 stays there until it ends.
- A share stops when the connection has to be rebuilt, because on Wayland
  starting it again would ask the person again.
- If a background effect can't run, the camera stays off. Sending the room
  unblurred would be worse.

## Not in this build

| | Why |
| --- | --- |
| Voice isolation (V12) | Needs an inference runtime, which the owner hasn't approved. The setting is kept and the enhanced level runs |
| Finding the person for V13 | The same. The compositing is complete and takes any `Segmenter`; the tests use a synthetic one |
| Previews on macOS 13, and any list on Wayland | The system offers neither. Wayland shows its own picker |
| Leaving the call out of shared sound on Linux | PulseAudio can't. `SystemAudio::WithCall` lets the window say so |
| Input gain, gate and own level on phones | The system captures the microphone there |

## Licences

[licenses/inventory.toml](licenses/inventory.toml) lists every locked crate, the
archives' digests and what they contain. `tests/licences.rs` compares it with the
lockfile, and `cargo deny` applies the main policy.

**The desktop archives may not be distributed yet.** LiveKit builds them with
H.264, which links FFmpeg (LGPL-2.1-or-later) and OpenH264 statically. The policy
doesn't allow the LGPL. [Our own build](webrtc-without-h264.md) leaves both out.
The owner has to choose between it and accepting the LGPL.
