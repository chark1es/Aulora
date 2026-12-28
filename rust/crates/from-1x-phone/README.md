# 1.x's own store on a phone

`aulora-from-1x-phone` reads the store of the 1.x app on an iPhone or an Android phone.

1.9.2 writes two files for 2.0, and [`aulora-from-1x`](../from-1x/README.md) reads those. **1.9.1 and older don't write
them.** For people who come from there, this crate makes the same two files, once, from what 1.x kept for itself. So
there is only one reader of messages and workspaces, for every system. The store is at least as new as the files, so it
counts first for everybody.

| Call | What it does |
| --- | --- |
| `Store::of_android(databases)`, `Store::of_iphone(support)` | Names the store. It reads nothing yet |
| `hand_over(store, theirs, ours)` | Puts both files into `migration/v1` below `ours`, a folder of our own, which is `Places::data` then. Call it before the first `Past::open`, and not after that |
| `tidy_up(ours)` | Removes those files again, once nothing of 1.x waits for the person any more |
| `forget_sign_ins(store)` | Removes the sign-ins of 1.x, after that |

## What to hold to

1. **An error of `hand_over` means "not now".** An iPhone that nobody has unlocked since it started can't read the store.
   Don't call `Past::open` then, because it looks only once. Ask again at the next start.
2. **`Found::Damaged` means "never".** 1.9.2 left no files either. Say so, and go on with `Past::open`.
3. **1.x's own files stay as they were.** The one exception comes at the very end: keys that begin with `aulora.auth.` are
   removed from its store. A store that is too damaged for that stays as it is: `forget_sign_ins` says false.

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
| `aulora.auth.cookie`, `aulora.auth.token:<origin>`, `aulora.auth.pendingHandoff` | Sign-ins, as plain text |
