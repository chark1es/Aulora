# Link registration

Release packages register `aulora://` links. A build run from source doesn't, so it
never takes links from an installed 1.x app.

- **Linux:** install [the desktop entry](dev.spwnd.aulora.desktop) to
  `/usr/share/applications`.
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
