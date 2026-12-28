# Client handoff files and recovery export

What the last 1.x clients leave behind for 2.0, and what people can export themselves.
This implements the [client replacement contract](architecture.md#client-replacement-during-cutover).

No file here contains a password, token, cookie or cached server endpoint. 2.0 asks each
address for its endpoints and requires a new sign-in.

[Beside Aulora 2](../releases.md#beside-aulora-2) says how people get the 2.0 app, and what its packages must
keep so that the 1.x updater can install them.

## Where the native files are

All three files are in `migration/v1` under the private data directory of `dev.spwnd.aulora`. 2.0
keeps that identifier, so it can read them after replacing the app in place.

| System | Directory |
| --- | --- |
| macOS | `~/Library/Application Support/dev.spwnd.aulora/migration/v1/` |
| Windows | `%APPDATA%\dev.spwnd.aulora\migration\v1\` |
| Linux | `$XDG_DATA_HOME/dev.spwnd.aulora/migration/v1/`, by default `~/.local/share/…` |
| iOS | `<app container>/Documents/migration/v1/` |
| Android | `/data/data/dev.spwnd.aulora/files/migration/v1/` (`Context.getFilesDir()`) |

The web client writes no file. 2.0 on the same origin reads `aulora.profiles.v1` and
`aulora.activeProfile.v1` from `localStorage`. The choices are there too, under the four keys in
[`choices-handoff.ts`](../../packages/core/src/choices-handoff.ts).

**Reading.** Each file is written in full to `<name>.new` and then moved over `<name>`.
Desktop and Android do that in one step. iOS removes the old file first, so if `<name>` is
missing, read `<name>.new`. If neither parses, say in words what the person can do.

`recovery.json` is written at the start, when the window is hidden and before an update. What was sent or discarded
since then can still be in it.

**In 2.0** [`aulora-from-1x`](../../rust/crates/from-1x/README.md) reads both files, for all native apps, and changes
neither, except when somebody deletes their account: then that account's part goes. Signing out changes nothing. If 1.x
runs at that moment or a file is locked, the person hears that, and the app tries again at each start. If nobody can say
whether 1.x runs, they also hear where the rest is. The old web view's store has everybody's data in one place, so it
only goes with the last account. Otherwise the desktop says where it is, for people who want to delete it themselves.
The desktop names the workspaces on its first page. Unsent messages can be copied there, and after signing in also put
into their conversation, where the person sends them.

**Whoever skipped 1.9.2** has none of these files. On phones,
[`aulora-from-1x-phone`](../../rust/crates/from-1x-phone/README.md) reads the older store of 1.x itself, once, also
because 1.9.1 leaves neither file. The desktop doesn't: the updater of 1.x always goes through 1.9.2, so this only
happens to somebody who installs 2.0 by hand over an older app. Its workspaces and unsent messages are then only in the
old web view's store. So:

- 2.0 and its installers delete nothing of it, not even after somebody deletes an account in 2.0. Only the Windows
  uninstaller does, if somebody ticks the box for it.
- The first page of the app says that there was an earlier one, that it may have unsent messages, and how to get them:
  install 1.9.2 over 2.0, open it once, and install 2.0 again. 2.0 looks for the files at every start.
- The [download page](releasing-2.md#where-servers-and-apps-look) asks people to send first what they have written.

## `profiles.json`

Refreshed at startup and whenever a workspace is added, removed or selected.

```json
{
  "format": "aulora-profile-handoff",
  "version": 1,
  "activeAddress": "https://chat.example.com",
  "profiles": [{ "address": "https://chat.example.com", "name": "Acme" }]
}
```

`activeAddress` is null or equals one `address`. Addresses are normalized by the 1.x rules:
scheme, lower-case host, optional port and path, and no trailing slash. Import the file once,
in one transaction. 2.0 can't open an address with a path, or one with `http://` outside of this device. It never
cuts the path off, because two workspaces could then become one. The first page names each of them and says to ask its
operator for the new address. Check each address again under the
[version gate](architecture.md#discovery-and-version-gate). An unreadable profile store never
replaces the file with an empty list.

## `recovery.json`

A private copy of unsent work, refreshed at startup, when the app is hidden and before a
desktop update installs. It is plain text inside the app's own directory.

```json
{
  "format": "aulora-recovery-snapshot",
  "version": 1,
  "accounts": [{ "server": "https://chat.example.com", "userId": "…", "items": [] }]
}
```

`server` and `userId` are null for legacy data whose account is unknown. Never assign it to
an account. `server` is the 1.x Convex origin, which can differ from the workspace address.

## `choices.json`

What the person chose for this device, refreshed at startup, when the app is hidden and before a
desktop update installs. A part that nobody has changed is null, so that 2.0's own default counts.
[The full example][choices] is what the tests of 1.x compare with.

| Field | Values |
| --- | --- |
| `format`, `version` | `aulora-choices-handoff`, `1` |
| `theme` | `system`, `dark` or `light`. Always null on phones |
| `messageAlignment` | `left` or `right`. Always null on phones |
| `voice` | The names, values and limits of `aulora.voiceSettings.v1`: noise suppression, gain, gate, volumes, push-to-talk, camera, background, sharing, joining muted or with the camera |
| `sounds` | `enabled`, `volume` from 0 to 2, and a switch for each of the six sounds in `events` |

Older apps write no such file. Read it once, check every value again, and never replace a choice that
somebody has already made in 2.0.

**What stays behind:**

- The chosen microphone, speaker and camera. Their IDs come from the web view and mean nothing outside it.
  2.0 begins with the system's own.
- A person's own background picture. If it was in use, `backgroundEffect` is `blur`, so that the room stays
  hidden.
- Where windows, side bars and folded groups were, and recent searches.

[choices]: ../../packages/core/test/fixtures/choices.json

## Items

Both the snapshot and the export use this shape:

| Field | Meaning |
| --- | --- |
| `id` | Queue ID, or `draft:<conversation>` |
| `state` | `draft`, `uncertain` or `rejected` |
| `text` | The message as typed |
| `channelId`, `threadRootId`, `replyToId` | 1.x IDs, or null |
| `createdAt` | Unix milliseconds, or null |
| `failureReason` | The message shown to the person, or null |
| `attachments[]` | `fileId`, `name`, `mime` and `size` |

`uncertain` means the send got no answer, so the server may have accepted it. 1.x queues a
message only after a first attempt, so every queued message is uncertain unless the server
refused it. 2.0 must never send any item by itself. Ask the person to check the
conversation and send it again.

## Recovery export

**Export unsent messages** is on the update-required screen, the connect screen, the
connection-error screens and the workspace menu. It needs no session and no server. There is
one file for each account and a separate one for unassigned legacy data.

`aulora-recovery-<date>.zip` contains:

| Path | Content |
| --- | --- |
| `README.txt` | What the archive is, and that it is private |
| `messages.txt` | The text for people, with uncertain sends and missing files marked |
| `manifest.json` | `format: "aulora-recovery"`, `version: 1` and the fields below |
| `attachments/<n>-<name>` | Files that were still on the device |

The manifest has `createdAt`, `client`, `scope` (`account` or `unassigned`), `server`,
`workspace`, `userId`, `counts` and `items`. Each attachment also has `status` (`included` or
`missing`) and `path`.

| Client | Destination |
| --- | --- |
| Desktop | A save dialog |
| iOS | A folder in Files |
| Android | A folder in the document picker |
| Browser | Downloads |

Originals stay on the device until the person chooses **Remove from this device** and
confirms. An item that changed after the export is kept.

**Attachments.** 1.x uploads a file before it queues the message, and keeps no copy. An
archive therefore usually names its files as missing. Phones include a file if it is still in
the app's cache.

**Older browsers.** A browser without `indexedDB.databases()` can't list the queues of every
account. The dialog says that its list may be incomplete.
