# libwebrtc without H.264

LiveKit's desktop archives contain FFmpeg and OpenH264, which
[block distribution](internals.md#licences). This describes a build of the same
revision without them, which is the only one that a desktop app may be given out
with. The owner has agreed to publish it. **It is built and not published yet,** so the
packages have no calls, and the tests link LiveKit's.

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

## Publish it

**The digests in the inventory are the switch for calls on the desktop.** There is no other. As
soon as all four below are there:

- `webrtc.py --features` says `--features calls`, and with it
  [the packages](../../../docs/rust-redesign/desktop-packages.md) are built with this library and nothing else
- the tests in `rust-shell.yml` and `rust-media.yml` link it too, instead of LiveKit's
- each finished program is searched for the names of FFmpeg and OpenH264, and has to have libwebrtc in it
- a release no longer says that the desktop has no calls

The current archives are from
[run 52253763240](https://github.com/chark1es/Aulora/actions/runs/52253763240) of 28 December 2026. GitHub keeps them
for a day, so take them from whoever has saved them, and compare the digests:

```toml
linux-x64 = "dc5c67aa470e4853cf1066ad138f991ff7298effd1b69994bde14e7734f037df"
linux-arm64 = "a09219863c544a5a826f33b9ca25241eb62c357ac681e2651f7de45fd29d061b"
mac-arm64 = "fb7cdbe1c838827723b24d25c0a51d3c92c4ee85cca81ebbecf101fab671e41a"
mac-x64 = "254bf13319a6cde58ae1ee9fe32e1069fb29c53e25cb1e105be9bb216027cd84"
win-x64 = "576094ef3c0a8756f62381c788c1681f7b52d88189efda53d93ec914a05c3f0d"
win-arm64 = "8fe00cee8b5f35723d10ca613bdbd5dff3804370946c31cfb554608ec828be01"
```

[The licences that the apps show](../../licenses/notices/README.md) are read from exactly these. If they are lost, the
workflow has to run again, and `notices.py --webrtc` after it: a new run can give other digests.

1. Publish the six `webrtc-<target>-release.zip`, each with its `.json` beside it, as the release that `url` in
   `[libwebrtc-without-h264]` names. **Make it a pre-release and never the latest one.** The updaters of 1.x
   install whatever GitHub calls the latest.
2. Only then copy the digests into `[libwebrtc-without-h264.archives]`. Before that, every job that fetches the library
   would fail.
3. Run the desktop's tests and packages once.

No release takes the two arm64 archives for Linux and Windows yet. The licences cover them, so they belong to it.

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
