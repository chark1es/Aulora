# What the 2.0 desktop packages have to look like

For whoever builds them. A 1.x app replaces itself with one of these packages, so it has to
accept them. This is read from `tauri-plugin-updater` 2.13.1, which every 1.x app since 1.5.0 at the
latest has, and from the packaging of Tauri 2.12.4, which 1.x is built with. **Nothing of it has been
tried with a real 2.0 package yet.**

[Where the apps look](releasing-2.md#where-servers-and-apps-look) and [the files that a release
expects](../../rust/deploy/release/parts.json) are fixed already. `release.py` writes the feed.

The job `packages` of the release checks what is marked with ✓, against the newest published 1.x.
[The same checks](../../.github/workflows/rust-release-packages.yml) go from 1.9.0 to 1.9.1 whenever somebody changes
them, so that they are known to pass for packages that work. No check starts the new app and looks at it. That is
[for a person](#try-before-the-release).

## On every system

- **Signature** ✓. Sign the finished file with the update key of 1.x (`TAURI_SIGNING_PRIVATE_KEY`). The
  `.sig` beside it holds the base64 text that `tauri signer sign` writes, and goes into the feed as it is. If its
  comment contains `version:`, that must be exactly the version of the release. Sign after everything
  else, because the signature covers every byte.
- **Version.** Higher than the installed one, without a `v`.
- **The updater checks nothing else.** Not the system's version, not the processor's features, not whether the
  new app starts. A computer that ran 1.x but can't run 2.0 loses its app. So the package or the feed has to
  hold back: compare the oldest macOS, Windows, glibc and graphics driver that 2.0 needs with those of
  1.x (macOS 10.15, glibc of Ubuntu 22.04), and tell the release worker if 2.0 needs more.
- **It doesn't go back.** Once the new package is in place, 1.x is gone.
- **Data stays**, because no installer touches it. 2.0 reads `migration/v1` in the folder of `dev.spwnd.aulora`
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

Tauri's own installer template does all of this, and the simplest way is to use it with product name
`Aulora`, publisher `SPWND` and install mode `currentUser`.

**What remains:** an update doesn't run the old uninstaller. Files that 2.0 doesn't overwrite stay in the
folder, such as `legal\`. Delete them by name in the installer. WebView2 belongs to the system and stays. The data of the old
web view stays in `%LOCALAPPDATA%\dev.spwnd.aulora`, and 2.0 needs it once for people who never started 1.9.2.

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
driver for Vulkan, belongs into `Recommends`, and the app has to say in words that it is missing. The check
installs 1.x and then 2.0 in fresh systems of Ubuntu 22.04, Ubuntu 24.04 and Debian 12.

**Sound and video** ✓. The app looks for GStreamer while it runs and starts without it. So the package recommends
these and never depends on them:

```text
Recommends: libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav
```

The last one plays H.264 films and M4A recordings. An update from 1.x with `dpkg -i` doesn't install them, and then
the app says at a film what is missing.

`dpkg` removes the files of the old package. Our entry is called `dev.spwnd.aulora.desktop` and that of 1.x
`Aulora.desktop`, so a pin in the dock can get lost.

## Try before the release

Each with the last 1.x release and one before it, signed with a key for tests:

1. Start 1.x with two workspaces and an unsent message, and let its server require 2.0.0.
2. "Update now". The new app starts by itself, shows both workspaces and asks to sign in.
3. An `aulora://` link opens the new app. There is one entry in the list of programs and one icon.
4. Microphone, camera and notifications work without a new question on macOS.
5. The new app updates itself through the same feed.
6. A changed byte in the package, and a signature of another file: both are refused, and 1.x still runs.
7. Too little space on the disk, and on macOS an app folder that belongs to somebody else.
