# libwebrtc without H.264

LiveKit's desktop archives contain FFmpeg and OpenH264, which
[block distribution](internals.md#licences). This describes a build of the same
revision without them. **It hasn't been run, and nothing uses it.** The default
stays LiveKit's archive until the owner decides.

## What brings them in

One GN argument, `rtc_use_h264`. In WebRTC's
[`modules/video_coding/BUILD.gn`](https://github.com/livekit/libwebrtc/blob/a6e44487fb2a1bf9d6e741fe25cb21d21d478215/modules/video_coding/BUILD.gn#L473)
it is the only condition on the H.264 target's dependencies on
`//third_party/ffmpeg` and `//third_party/openh264`.

| LiveKit's script | `rtc_use_h264` | FFmpeg and OpenH264 in the archive |
| --- | --- | --- |
| Linux | `true`, with `ffmpeg_branding="Chrome"` | yes |
| Windows | `true`, with `ffmpeg_branding="Chrome"` | yes |
| macOS | `true` | yes |
| iOS | `false` | no |
| Android | `false` | no |

**So calls on phones need no build of ours.** The packages for a release take LiveKit's archives, and
[`check.py`](../../apps/mobile-ios/check.py) for the iPhone and
[`check-native.py`](../../apps/mobile-android/check-native.py) for Android look for these names in the finished app.

LiveKit's own phone archives are therefore the evidence that switching it off is
enough. The iOS device and Android ARM archives of this release list neither
library and contain none of the names that `webrtc_build.py` looks for, nor do Android's
two others, while the
Linux and Windows ones contain all of them. For macOS the evidence is the build
argument and the archive's list of licences; its symbols weren't read.

- `proprietary_codecs` only sets the default of `rtc_use_h264`, and
  `ffmpeg_branding` only chooses FFmpeg's codecs. Neither needs changing once
  `rtc_use_h264` is off.
- `rtc_use_h265` stays as LiveKit has it. It adds parsing and the systems' own
  HEVC support, and no library.

**Android** has the same through `MediaCodec`: LiveKit's Java classes can ask for the phone's own codecs, and bring
none.

**On macOS and iOS** H.264 and HEVC also come from VideoToolbox, a system
framework. That code is separate and stays in, so nothing of it is distributed
with Aulora. A Mac can still encode and decode H.264 after the change. Whether
Apple's terms cover the patents for every use is a legal question that this
doesn't answer.

## Build it

[webrtc-without-h264.yml](../../../.github/workflows/webrtc-without-h264.yml) is
started by hand, for one target or all six. For each it:

1. fetches LiveKit's scripts, depot_tools and WebRTC at the commits in
   [the inventory](licenses/inventory.toml). LiveKit's script names a branch of
   WebRTC, which has moved on since the release, and takes the newest depot_tools
2. changes only `rtc_use_h264` and `ffmpeg_branding`
3. builds with LiveKit's script
4. refuses the result if `args.gn` doesn't say `rtc_use_h264 = false`, if any
   FFmpeg or OpenH264 name is left in the library, or if it contains a library
   that nobody has reviewed
5. packs it and records its arguments, toolchain, dependencies, licences and
   SHA-256 in a JSON file next to it

**Time.** LiveKit's CI built this release on standard GitHub runners in:

| Target | Minutes |
| --- | --- |
| linux-x64, linux-arm64 | 25, 30 |
| mac-arm64, mac-x64 | 34, 35 |
| win-arm64, win-x64 | 46, 52 |

That is about 3 h 45 min of runner time for all six, and an hour if they run side
by side. Ours should take about as long, plus a few minutes to pack. Both are far
below GitHub's six hours; the jobs stop after three.

## Use it

1. With the owner's yes, attach the archives to the release that `url` in
   `[libwebrtc-without-h264]` names, and copy the digests that the runs print
   into `[libwebrtc-without-h264.archives]`. **Make it a pre-release and never the
   latest one.** The updaters of 1.x install whatever GitHub calls the latest.
2. Start the *Rust call engine* workflow by hand with *without-h264*. It runs the
   desktop tests and the live call with this build.
3. After the owner's decision, move `url` and the archives into `[libwebrtc]` for
   the desktop targets and remove the two blocked components.

`webrtc.py TARGET DIRECTORY --without-h264` fetches it for a local build. The
engine never sends H.264, whichever build it links, because the server doesn't offer
it to a call.

**The server has to agree.** Without H.264, Windows and Linux can't decode it, so
nobody in the room may send it. Leave H.264 and H.265 out of LiveKit's
`room.enabled_codecs`, as
[LiveKit's settings](internals.md#settings-of-livekit) do. LiveKit then moves a
browser that prefers H.264 to VP8.

## Do VP8, VP9 and AV1 cover everything?

VP8 does. Browsers have to implement both VP8 and H.264 for WebRTC
([RFC 7742](https://www.rfc-editor.org/rfc/rfc7742#section-5)), so every browser
that can join a call can send and show VP8. The same rule asks apps like ours for
H.264 too, so without it Aulora no longer follows that part of the standard. In
our own rooms this has no effect as long as the server's list leaves H.264 out.

| Case | Codec | Without H.264 |
| --- | --- | --- |
| Cameras, V01, V07, V10, V14 | VP8 with simulcast | Unchanged. The engine never used H.264 here |
| Desktop screen and window share, V08, D09 | VP9, or AV1 by setting, and VP8 if anyone needs it | Unchanged by default. The *H.264* setting counts as automatic |
| Sound, transcription and shared sound, V11, H08 | Opus | Unchanged |
| Phones, M06 | Sound only for now | Unchanged. Their archives have no H.264 library already |
| Members and guests in browsers, H05 to H07, M9 | VP8 cameras, VP8 or VP9 shares | Works in both directions, if the server's list leaves H.264 out |
| Tab sharing from a browser, V08 | VP8, or VP9 with a VP8 fallback | As above. 1.x preferred H.264 in Safari, which has to support VP8 too |
| Call window and browser picture-in-picture, D10, V15 | Whatever the tile shows | Unchanged |

**Safari before 16 can't show VP9, and Safari may not show AV1.** LiveKit's
browser SDK can send a second VP8 copy for such viewers, and the Rust SDK can't.
So each client says what it can show when it joins, the server keeps the list that
everyone in the call shares, and a share uses only what is in it.

These are findings from the specifications and source. No browser has joined a
room with this engine yet.

## Cost in hardware encoding

LiveKit's SDK has these hardware encoders, whichever libwebrtc it links:

| System | Hardware encoder | Lost by never sending H.264 |
| --- | --- | --- |
| macOS | VideoToolbox: H.264 and HEVC | The only hardware encoding for shares |
| Windows | none | nothing |
| Linux | VA-API: H.264 only | The only hardware encoding, on machines that have it |
| Windows and Linux with NVIDIA | NVENC: H.264, HEVC and, on newer cards, AV1. Only if built with the CUDA headers, which ours isn't | nothing |

- **By default nothing gets slower.** Cameras use VP8 and shares VP9, and the
  SDK encodes both in software on every desktop, with or without H.264.
- What is gone is the *option* of a hardware H.264 share, which 1.x had. It matters
  most for a 1440p or 4K share at 60 frames on a laptop. Those would stay in software,
  with more processor use, heat and battery drain. The size of that isn't known:
  it has to be measured on real machines in M0e.
- Receiving is the same: VP8, VP9 and AV1 are decoded in software today.
- The way back to hardware encoding without H.264 is AV1 on newer graphics
  cards. The SDK supports only NVIDIA's.
