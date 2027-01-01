# Inside the call engine

What the [interface](README.md) doesn't need to know.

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
| Sound on phones | [phone.rs](src/phone.rs) |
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
  connected. The phase stays `Connecting` or `Restarting`, because the engine goes
  on trying. After a minute it stops with `Notice::Lost`.
- In a call that was transcribed when we came in, the microphone's track carries
  silence until the notice has stood, and so does the system's sound. The time counts
  on the engine's own clock from `NoticeShown`. A repaired connection is still the same
  call, and doesn't ask again.
- The connection to the transcriber is direct, without the system's proxy, as the
  calls are. It asks for a sign of life every 10 seconds, and is given up after 30
  seconds without one.
- Muting stops the track. Push-to-talk sends silence between words, which costs
  almost nothing and starts without a delay.
- Three poor samples in a row (about nine seconds) halve the camera, and three
  more turn it off. It never steps up by itself. *Undo* restores it and stops
  this for the call.
- Cameras are always VP8. Shares are VP9, or AV1 by setting, as long as everyone in
  the call can show that. Otherwise they are VP9 or VP8, also when someone joins in the
  middle: the picture stops for a moment, but the capture goes on. A share never
  moves back up until it ends. H.264 is never sent, and its setting from 1.x counts as
  automatic.
- A share stops when the connection has to be rebuilt, because on Wayland
  starting it again would ask the person again.
- On Wayland the capture begins before the person has chosen anything. Until its first
  picture comes, `media.sharing` is off, whoever shares goes on, and no sound is
  recorded. Each share has a destination of its own for its pictures, so a capture that
  is still closing can't send into the next one.
- If a background effect can't run, the camera stays off. Sending the room
  unblurred would be worse.
- **An unplugged camera** turns off with `Problem::Camera`. The engine doesn't take
  another by itself, because it could show what nobody meant to show. A microphone
  or speaker that is gone is replaced by the system's default, and used again when
  it comes back.
- Reports about our own media go to the server one at a time, and only the newest is
  repeated after an outage. So others never see an old state for good.
- What LiveKit doesn't take is `Problem::NotSent`, and is sent again every 3 seconds.
- Quitting in the middle of a join gives the seat back as soon as it arrives.

## Settings of LiveKit

[The server's README](../../backend/src/calls/README.md#what-livekit-needs) has what
it needs itself, such as `token_revocation`. The engine adds these, checked against
LiveKit 1.14.1:

```yaml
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
rtc:
  # Only if LiveKit runs on more than one network, for example with Docker's host
  # network, and has a `node_ip`. It opens its port on each of them but names only that
  # address, and may then drop all that comes through the relay.
  interfaces:
    excludes: [docker0]
```

The list replaces LiveKit's own, so leaving out `video/rtx` would also turn off the
repair of lost video. [m0e's configuration](../../m0e/livekit.yaml) uses the same
values, and CI's live call depends on them.

**The engine contacts LiveKit and the relays from `Grant::relays`, and nobody else.**
LiveKit names public STUN servers of other companies in every join answer, and the SDK
would ask them. It offers no way to take only a part of that list, so the engine
replaces all of it, and LiveKit's built-in relay isn't used either. A server that needs
a relay has to run its own, as the installer does with coturn.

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

## Not in this build

| | Why |
| --- | --- |
| Voice isolation (V12) | Not in 2.0. Whoever had it in 1.x gets the enhanced level |
| Backgrounds on phones (V13) | `phone::hosts` has no effects yet, so the camera stays off for whoever hid their room, and the app asks. Computers find the person with [`crates/person`](../person/README.md) |
| Transcribing people on phones | libwebrtc has the microphone there and doesn't hand its sound out, so they are missing from transcripts. `StoppedBecause::Unsupported` lets the window say so |
| Previews on macOS 13, and any list on Wayland | The system offers neither. Wayland shows its own picker |
| Leaving the call out of shared sound on Linux | PulseAudio can't. `SystemAudio::WithCall` lets the window say so |
| Input gain, gate and own level on phones | The system captures the microphone there |

## Licences

[licenses/inventory.toml](licenses/inventory.toml) lists every locked crate, the
archives' digests and what they contain. `tests/licences.rs` compares it with the
lockfile, and `cargo deny` applies the main policy.

**The desktop archives may not be distributed yet.** LiveKit builds them with
H.264, which links FFmpeg (LGPL-2.1-or-later) and OpenH264 statically. The policy
doesn't allow the LGPL. [Our own build](webrtc-without-h264.md) leaves both out, and
is the one for packages. `webrtc_build.py program FILE` looks into a finished app.
