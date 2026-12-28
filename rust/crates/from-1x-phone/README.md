# 1.x's own store on a phone

`aulora-from-1x-phone` reads the store of the 1.x app on an iPhone or an Android phone.

1.9.2 writes two files for 2.0, and [`aulora-from-1x`](../from-1x/README.md) reads those. **1.9.1 and older don't write
them.** For people who come from there, this crate makes the same two files, once, from what 1.x kept for itself. So
there is only one reader of messages and workspaces, for every system. The store is at least as new as the files, so it
counts first for everybody.

| Call | What it does |
| --- | --- |
| `Store::of_android(databases)`, `Store::of_iphone(support)` | Names the store. It reads nothing yet |
| `find(store, theirs, ours)` | Reads the store once, puts both files into `ours`, and opens them as a `Past`. It also has what somebody chose for calls and sounds, as the text of `choices.json` |
| `took_choices(ours)` | Removes our copy of those choices. Until then `find` hands them over at every start |
| `leave(store, ours, messages)` | Removes the sign-ins of 1.x, and with `messages` also our copy of its messages |

Both wait for the disk, so call them away from the main thread. `aulora-screens` takes the `Past`, and says with
`Hint::Leave1x` when to call `leave`.

## What to hold to

1. **An error of `find` means "not now".** An iPhone that nobody has unlocked since it started can't read the store. Ask
   again at the next start, and show nothing about 1.x until then.
2. **1.x's own files stay as they were.** The one exception comes at the very end: keys that begin with `aulora.auth.` are
   removed from its store, once the person has seen or copied everything. A store that is too damaged for that stays as it
   is, because it can have messages that nobody has seen.
3. **`ours` belongs to this crate alone.** Two empty files in it say what is done: `1x-is-read` and `1x-is-over`.
   The checks of the update on both phones look for `1x-is-read`, `from-1x.json` and `migration/v1` in it.

## The store

React Native's AsyncStorage 2.2.0, as in 1.x's `bun.lock`:

| | Where | What |
| --- | --- | --- |
| Android | `databases/RKStorage` | SQLite, with the table `catalystLocalStorage (key, value)` |
| iPhone | `Library/Application Support/<ID of the app>/RCTAsyncLocalStorage_V1` | `manifest.json` has every key. A value above 1024 characters is `null` there, and in a file named by the MD5 of its key |

| Key | What 1.x keeps there |
| --- | --- |
| `aulora.profiles.v1`, `aulora.activeProfile.v1` | The workspaces, and the one that was open |
| `aulora/outbox/<server>/<user>` | Messages that wait to be sent |
| `aulora/draft/<server>/<user>/<conversation>` | Drafts, from 1.9.2 on |
| `aulora.voiceSettings.v1`, `aulora.soundSettings.v1` | What somebody chose for calls and sounds |
| `aulora.auth.cookie`, `aulora.auth.token:<origin>`, `aulora.auth.pendingHandoff` | Sign-ins, as plain text |
