# Link registration

Release packages register `aulora://` links. A build run from source doesn't, so it
never takes links from an installed 1.x app.

- **Linux:** install [the desktop entry](dev.spwnd.aulora.desktop) to
  `/usr/share/applications`. Keep its name: every window gives the compositor
  the same one, which finds the icon and lets a link bring the window forward.
- **macOS:** add this to the bundle's `Info.plist`. The system delivers links to
  the running app.

  ```xml
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>dev.spwnd.aulora</string>
    <key>CFBundleURLSchemes</key><array><string>aulora</string></array>
  </dict></array>
  ```

- **Windows:** the installer writes `HKCU\Software\Classes\aulora` with an empty
  `URL Protocol` value and `shell\open\command` set to `"<path>\aulora-desktop.exe" "%1"`.

To try a link without registering it, pass it as the only argument:
`aulora-desktop aulora://open/RS/drive`.

# Sound and video on Linux

The app looks for GStreamer while it runs and starts without it, so a package never depends on it. [The requirements
of the packages](../../../../docs/rust-redesign/desktop-packages.md#debian-and-ubuntu) name what the `.deb` recommends,
and what the AppImage must not bring along.
