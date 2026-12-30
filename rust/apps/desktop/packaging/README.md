# The packages of the desktop app

What a 1.x app expects of them, and what the owner has to set up, is in
[desktop-packages.md](../../../../docs/rust-redesign/desktop-packages.md). `rust-release-desktop.yml` runs these:

| File | What it is for |
| --- | --- |
| [`linux.sh`](linux.sh), [`AppRun`](AppRun) | The `.deb` and the AppImage |
| [`macos.sh`](macos.sh), [`Info.plist`](Info.plist), [`Entitlements.plist`](Entitlements.plist) | The app, its signature, the update and the `.dmg` |
| [`windows.ps1`](windows.ps1), [`aulora.nsi`](aulora.nsi) | The installer, and the icon and version in the program |
| [`try_exchange.py`](try_exchange.py) | Whether an installed app can become the new one, and still starts if that is interrupted |
| [`install-update.sh`](install-update.sh), [`dev.spwnd.aulora.policy`](dev.spwnd.aulora.policy), [`update-key`](update-key) | Only in the `.deb`: what installs an update as an administrator, the question that the system asks before that, and the key that it trusts |
| [`legal.py`](legal.py) | The licence files that stand beside the app |
| [`signatures.sh`](signatures.sh) | Signs the updates, and compares the files with `parts.json` |

Each says at its top how to call it. They build no program themselves. `AULORA_VERSION` gives it its version, and without
that it has the one of the workspace.

**A new library on Linux** stops the build, because an update fetches none. Load it while the app runs, or bring it along
in `linux.sh`. Only those of calls belong to the system: `linux.sh` lets the package ask for them if the program needs them.

# Link registration

Release packages register `aulora://` links. A build run from source doesn't, so it
never takes links from an installed 1.x app.

- **Linux:** the `.deb` installs [the desktop entry](dev.spwnd.aulora.desktop) to
  `/usr/share/applications`. Keep its name: every window gives the compositor
  the same one, which finds the icon and lets a link bring the window forward.
- **macOS:** `CFBundleURLTypes` in [`Info.plist`](Info.plist) names them. The system delivers links to
  the running app.

- **Windows:** the installer writes `HKCU\Software\Classes\aulora` with an empty
  `URL Protocol` value and `shell\open\command` set to `"<path>\aulora-desktop.exe" "%1"`.

To try a link without registering it, pass it as the only argument:
`aulora-desktop aulora://open/RS/drive`.

# Sound and video on Linux

The app looks for GStreamer while it runs and starts without it, so a package never depends on it. [The requirements
of the packages](../../../../docs/rust-redesign/desktop-packages.md#debian-and-ubuntu) name what the `.deb` recommends,
and what the AppImage must not bring along.
