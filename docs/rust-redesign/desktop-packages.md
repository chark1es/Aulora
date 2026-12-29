# What the 2.0 desktop packages have to look like

For whoever builds them. A 1.x app replaces itself with one of these packages, so it has to
accept them. This is read from `tauri-plugin-updater` 2.13.1, which every 1.x app since 1.5.0 at the
latest has, and from the packaging of Tauri 2.12.4, which 1.x is built with. **Nobody has updated a real app to 2.0
yet.**

[Where the apps look](releasing-2.md#where-servers-and-apps-look) and [the files that a release
expects](../../rust/deploy/release/parts.json) are fixed already. `release.py` writes the feed.

The job `packages` of the release first installs them where Aulora never was, starts the app and waits whether it stays:
the `.deb` in fresh systems of Ubuntu 22.04, Ubuntu 24.04 and Debian 12, the AppImage, the installer for Windows and the
app for Macs with an Apple chip. **Nothing goes out if that fails.**

It then checks what is marked with ✓, against the newest published 1.x. That only warns, because 2.0 doesn't wait for 1.x.
[The same checks](../../.github/workflows/rust-release-packages.yml) go from 1.9.0 to 1.9.1 whenever somebody changes
them, so that they are known to pass for packages that work. No check looks at what the app shows. That is
[for a person](#try-before-the-release).

## How they are built

[`rust-release-desktop.yml`](../../.github/workflows/rust-release-desktop.yml) builds them with the scripts in
[`packaging`](../../rust/apps/desktop/packaging/README.md):

| Job | What it does | Secrets |
| --- | --- | --- |
| `icons` | Makes every size out of the picture of 1.x | none |
| `linux`, `windows`, `mac` | Compile, and put the packages together. On Linux in Ubuntu 22.04, like 1.x | none |
| `mac-signed` | Signs the app, asks Apple, puts the ticket inside, and packs | Apple's, from `release-signing` |
| `signed` | Signs what apps update themselves with, and compares the files with `parts.json` | The update key, from `release-signing` |
| `mac-unsigned`, `unsigned` | The same without Apple, and with a key that ends with the run | none |

**The real identities are used only if a run of [`rust-release.yml`](../../.github/workflows/rust-release.yml) publishes,
or if somebody ticks `signed` for a dry run.** A pull request that changes the packaging gets unsigned packages, and all
checks below that need no identity.

**Calls are left out** until [our libwebrtc without H.264](../../rust/crates/media/webrtc-without-h264.md#publish-it) is
published. Its digests in the engine's inventory are the switch: with them, the job `calls` turns calls on for all systems
at once. Each program is then searched for what may not be in it.

### What the owner has to set up or confirm

Names only. The values are in the environment `release-signing` since 1.x, and nobody has to copy or show one.

- [ ] `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are still there. **Without this key no 1.x app
      takes 2.0**
- [ ] `MACOS_CERTIFICATE_BASE64`, `MACOS_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` and `APPLE_TEAM_ID` are those of
      1.x, and the certificate is good for longer than the release takes
- [ ] `APPLE_API_PRIVATE_KEY`, `APPLE_API_KEY` and `APPLE_API_ISSUER` still work, and Apple's current agreements are
      accepted. Otherwise the notarization is refused
- [ ] `release-signing` allows the tags `aulora-*` beside `main`, and has a reviewer
- [ ] The Windows installer stays without a signature, as in 1.x. Windows then warns people who install it by hand
- [ ] The oldest systems. Nobody has started 2.0 on one of them yet:

      | | 1.x | 2.0, as the packages are made now |
      | --- | --- | --- |
      | Windows | 10, with WebView2 | 10, version 1809, and a graphics driver with Direct3D 10.1 |
      | Mac with an Intel chip | macOS 10.15 | macOS 12 |
      | Mac with an Apple chip | macOS 11 | macOS 12 |
      | Linux | glibc of Ubuntu 22.04 | the same, and a driver for Vulkan or EGL |

      With calls, a Mac needs macOS 12.3: sharing a screen uses a part of the system that came with it, and without that
      the app wouldn't start
- [ ] `"ready": true` in `parts.json`, and then one dry run on `main` with `signed`. A dry run leaves out what isn't
      ready, so it can't come first. If it fails, set it back

## On every system

- **Signature** ✓. Sign the finished file with the update key of 1.x (`TAURI_SIGNING_PRIVATE_KEY`). The
  `.sig` beside it holds the base64 text that `tauri signer sign` writes, and goes into the feed as it is. If its
  comment contains `version:`, that must be exactly the version of the release. Sign after everything
  else, because the signature covers every byte.
- **Version.** Higher than the installed one, without a `v`.
- **The updater checks nothing else.** Not the system's version, not the processor's features, not whether the
  new app starts. A computer that ran 1.x but can't run 2.0 loses its app. 2.0 needs more than 1.x did: macOS 12
  instead of 10.15, and Windows 10 version 1809. So `needs` in
  [`parts.json`](../../rust/deploy/release/parts.json) goes into the feed, and 2.0 compares it with the system before it
  offers a newer version. Apps of 1.x never see this feed. On Windows the installer refuses too, but a Mac takes every
  bundle.
- **It doesn't go back.** Once the new package is in place, 1.x is gone.
- **Data stays**, because no installer touches it. 2.0 keeps its own in `dev.spwnd.aulora/2`, inside of 1.x's folder and
  apart from its files. Whoever goes back finds everything as it was. 2.0 reads `migration/v1` in the folder of `dev.spwnd.aulora`
  ([the contract](client-handoff.md)). Delete nothing else there before that has worked.

## macOS

| | |
| --- | --- |
| File | `Aulora_<version>_darwin-<arch>.app.tar.gz`, one for each processor |
| Inside ✓ | One folder `Aulora.app/`. The first part of every path is cut off, so paths must not begin with `./`, and nothing may lie beside that folder, such as `._` files |
| Identity ✓ | Bundle ID `dev.spwnd.aulora`, signed by the same Apple team. Otherwise the system asks again for microphone, camera and notifications |
| Signing ✓ | Developer ID, hardened runtime with the entitlements for microphone and camera, notarized, and the ticket stapled **before** packing |
| `Info.plist` ✓ | `CFBundleExecutable` (1.x starts whatever stands there), the link scheme `aulora`, the two texts for microphone and camera, `LSMinimumSystemVersion` |

The old bundle is moved away and the new one takes its path, so nothing of the old app remains. That works
under another name of the bundle too. If the folder needs an administrator, macOS asks for the password.

The `.dmg` is only for people who install by hand.

## Windows

| | |
| --- | --- |
| File | `Aulora_<version>_x64-setup.exe`. A real installer, or an `.msi`. Never the program itself, because 1.x runs whatever it gets |
| How it is started | `/P /UPDATE /R /ARGS <arguments of the app>`, without administrator rights. 1.x ends at the same moment |
| What it must do ✓ | Ask nothing, wait until the old app has ended, install, and with `/R` start the new app |
| Where ✓ | The folder in `HKCU\Software\SPWND\Aulora` (default value), otherwise `%LOCALAPPDATA%\Aulora` |
| Program ✓ | `aulora-desktop.exe`. Shortcuts, pins on the taskbar and the link scheme point to it |
| Entry in the list of programs ✓ | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Aulora`, with the values that 1.x writes, so that there is one entry and not two |
| Links ✓ | `HKCU\Software\Classes\aulora`, as in [the packaging notes](../../rust/apps/desktop/packaging/README.md) |
| Shortcuts | App ID `dev.spwnd.aulora`, which notifications need |

[Our installer](../../rust/apps/desktop/packaging/aulora.nsi) does this like the one that Tauri made for 1.x, with the same
version of NSIS and the same values. It changes nothing if the old app doesn't end, or if Windows is older than Windows
10, version 1809. In that case it starts the old app again.

**What remains:** an update doesn't run the old uninstaller, so ours removes the folder `legal` of 1.x itself. WebView2 belongs to the system and stays. The data of the old
web view stays in `%LOCALAPPDATA%\dev.spwnd.aulora`, and it has what somebody never sent.

1.x's installers have no Windows signature. The updater doesn't ask for one.

## Linux AppImage

| | |
| --- | --- |
| File ✓ | `Aulora_<version>_amd64.AppImage`, not packed. x86-64 only, like 1.x |
| How | Its bytes replace the old file. Path, **file name** and permissions stay, so it may go on being called `Aulora_1.9.2_amd64.AppImage` |
| Restart | The old app starts the same path. The new one inherits its environment, in which `LD_LIBRARY_PATH`, `APPDIR` and the variables of GTK can still point into the old image. `AppRun` has to set or clear them |

**Sound and video** come from the GStreamer of the system. Don't pack GStreamer or GLib, and let `AppRun` clear every
variable that begins with `GST_` too. Otherwise the app can load plugins from the old image, or two versions of GLib.

1.x made itself the handler of `aulora://` in `~/.local/share/applications/aulora-desktop-handler.desktop`. That
entry starts the same path with the link as its argument, so 2.0 gets links if it takes them that way.

## Debian and Ubuntu

| | |
| --- | --- |
| File | `Aulora_<version>_amd64.deb` with a `.sig`, in the feed as `linux-x86_64-deb`. Without that entry the updater takes the AppImage and refuses it |
| Package ✓ | `aulora`. Previews need `2.0.0~rc.1` inside the package, because Debian sorts `2.0.0-rc.1` after `2.0.0` |
| How ✓ | `dpkg -i` as root, after the system's question for a password |
| Program ✓ | `/usr/bin/aulora-desktop`. 1.x starts it again under that path, and the handler above names it |

**No new dependencies** ✓. `dpkg -i` fetches none. 1.x needs `libwebkit2gtk-4.1-0`, `libgtk-3-0` and
`libayatana-appindicator3-1`. If 2.0 needs a package that they don't bring along, the installation fails
halfway and the old app no longer starts. So put it into the package. What the program only looks for at runtime, such as a
driver for Vulkan, belongs into `Recommends`, and the app has to say in words that it is missing. `libxkbcommon-x11`
isn't there with 1.x, so it comes along in `/usr/lib/aulora`, with the `libxkbcommon` that it was built with. The build
stops if the program needs any other library that 1.x doesn't bring. The check
installs 1.x and then 2.0 in fresh systems of Ubuntu 22.04, Ubuntu 24.04 and Debian 12.

**With calls** the package also depends on `libasound2`, `libpulse0` and `libglib2.0-0`. 1.x needed the last two, and
whoever hears anything on a computer has the first. The AppImage takes them from the system as well.

**Sound and video** ✓. The app looks for GStreamer while it runs and starts without it. So the package recommends
these and never depends on them:

```text
Recommends: libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav
```

The last one plays H.264 films and M4A recordings. An update from 1.x with `dpkg -i` doesn't install them, and then
the app says at a film what is missing.

`dpkg` removes the files of the old package. Our entry is called `dev.spwnd.aulora.desktop` and that of 1.x
`Aulora.desktop`, so a pin in the dock can get lost.

## How 2.0 updates itself

[`aulora-client-update`](../../rust/crates/client-update/README.md) does it, with the same feed, key and packages. Three
things are stricter than in 1.x:

- **The signature has to name the version.** `signatures.sh` signs it with each package. So nobody who can change the feed
  can hand out an old release as a new one.
- **An AppImage and a Mac app are exchanged in one step,** beside the old one. If that fails, the old one is still there.
- **A `.deb` asks for the password only through the system** (`pkexec`). 1.x also asked in a window of its own, and passed
  the password on. Without `pkexec` the app says that the package has to be installed by hand.

The job `exchange` tries this on each system with a feed on that machine: a good package, a changed one, one with the
signature of another file, and an old one that calls itself new.

## Try before the release

Each with the last 1.x release and one before it, signed with a key for tests:

1. Start 1.x with two workspaces and an unsent message, and let its server require 2.0.0.
2. "Update now". The new app starts by itself, shows both workspaces and asks to sign in.
3. An `aulora://` link opens the new app. There is one entry in the list of programs and one icon.
4. Microphone, camera and notifications work without a new question on macOS.
5. The new app updates itself through the same feed.
6. A changed byte in the package, and a signature of another file: both are refused, and 1.x still runs.
7. Too little space on the disk, and on macOS an app folder that belongs to somebody else.
