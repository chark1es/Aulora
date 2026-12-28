# For you, on the desktop

`aulora-for-you` draws what waits for someone and the settings for notices, and runs
[`aulora-client-notices`](../notices/README.md) once for all windows. The rules are there, and nothing here
decides whether something is announced.

**Owner:** the notices worker.

| Part | What it does |
| --- | --- |
| [`Model`](src/model.rs) | One for the app. Follows all accounts, does what each step says, and lets a call ring |
| [`System`](src/lib.rs) | What the app brings: showing a notice, sounds, the badge, and what is in front of someone. It is in `apps/desktop/src/notices.rs` |
| `for-you` ([page](src/page.rs)) | The list. Tab or the arrow keys go through it, Enter opens an entry |
| `notifications` ([settings](src/settings.rs)) | This device, the workspace, and each channel or category |
| [`way`, `views`](src/lib.rs) | From a place to a link, and from what windows show to places |

A feature says something of its own with `Access::notify`. The model hears it and gives it to
`Notices::tell`, so quiet hours, mutes and what is in front of someone count there too.

The accounts tell nobody about an answer to themselves, such as a name. So the app asks `Model::is_behind`
whenever they change, and then calls `Model::look`.

## On each system

| | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Notices | GPUI | GPUI, only from an app bundle | [Its own part](../../apps/desktop/src/notices/linux.rs) on the session bus: GPUI can't take a notice away there, and doesn't guard its text |
| Number | On the taskbar and the tray | In the Dock | On docks that know `com.canonical.Unity.LauncherEntry`, and the tray |
| Sounds | `PlaySoundW` | `NSSound` | `pw-play`, `paplay` or `aplay`, whichever is there |

A click goes nowhere once the app has ended. So its notices go with it, and the next start doesn't announce them
again.
