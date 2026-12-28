# What 1.x has left

`aulora-from-1x` reads the workspaces, the unsent messages and the choices that the 1.x app writes for 2.0. The desktop app and the
phones use it. [The contract](../../../docs/rust-redesign/client-handoff.md) says what is in the files and where.

**Owner:** the desktop worker.

| Call | What it does |
| --- | --- |
| `Places::of_this_person()` | Where 1.x keeps its files on a computer. A phone fills in `data` itself |
| `Past::open(folder, places)` | Reads both files. `folder` is one of the app's own. Call it away from the interface |
| `workspaces()`, `is_unlisted()` | Where somebody can sign in again, by name. Or that they have to know the address |
| `elsewhere()` | Workspaces at an address that no server of 2.0 can have, with a path or with `http://`. Say `Elsewhere::words` of each |
| `is_older()` | 1.x was here before 1.9.2, so what somebody never sent is only in its own store. Say `OLDER` |
| `arrived(address)` | Somebody is signed in there now, so it isn't offered any more |
| `work()` | Everything unsent, for someone who isn't signed in. It can only be copied |
| `work_of(user)` | What this person wrote |
| `unowned()` | What 1.x knew no owner of. It belongs to no account and can only be copied |
| `theme()`, `voice()`, `sounds()` | What somebody chose for this device. Never put it over a choice that was made in 2.0 |
| `was_blurred()` | Whether their room was blurred in calls. 1.x says the same for a picture of their own, which stays there |
| `chosen(part)` | 2.0 has saved this, or has a choice of its own. Until then it is offered again after each start |
| `done(key)` | Somebody has taken it over, or doesn't want to see it any more |
| `forget(user, address, runs)` | Somebody deleted this account. Removes what 1.x has of it. `Removal::words` says what is left |
| `leave(user, address)`, `leftovers()`, `removed(…)` | The same as `forget` in three steps. `Leftovers::remove(runs)` is the slow one, for another thread. The desktop does it like this |
| `returned(user)` | Somebody is signed in there, so the account isn't deleted. Nothing more of it is removed |
| `forget_again(runs)` | Once after each start, for what couldn't be removed before. **Call `returned` for everybody who is signed in first,** or an account that is still there loses what is left |
| `remove(gone, folder, &[])` | The same for one folder with 1.x's files, for a phone that has a copy of them |

## What to hold to

1. **Never send any of it.** Put it into a conversation's draft when somebody asks for that, and let them send it.
2. **`Uncertain` can have arrived.** `State::words` says so. Show that beside the text. The list can also be older than
   the last minutes of 1.x, so anything in it can have been sent since. Never say that nothing was.
3. **Change nothing in 1.x's folder,** so that going back works. The one exception is below. Our own file has keys and addresses, and no word of a
   message.
4. **Ask `work_of` after every sign-in.** The person's ID is the same in 2.0. The address in `server` isn't: 1.x talked to
   another one than that of the workspace.

## When somebody deletes their account

Signing out and a session that ends change nothing here. After a deletion in 2.0:

- The account's messages go from `recovery.json` and its workspace from `profiles.json`. The rest of both files stays.
- **1.x has one web view store for everybody who used it on this computer.** One account can't be taken out of it. It
  goes only if 1.x's own two files are there and name nobody else. Whoever used 1.x here before, has nothing unsent and
  had the same workspace isn't in them: they lose a sign-in and a copy of what the server has.
- It has to be 1.x's own folder, by its exact name. A link in the place of it or of a store is neither followed nor
  removed. One inside a store goes, and what it leads to stays.
- **Only the exact names in `places.rs` go, never the folder that they are in.** If that folder has a name that isn't
  listed there, nothing is removed, and `Removal::words` says so: it can be a part of the store that nobody has seen.
- If the store stays for good for one of these reasons, `Leftovers::words` also names each part and its folder, and warns
  that others' data is in there. That is for the desktop, where people can go there themselves.
- On Linux there are seven names, seen on Ubuntu 22.04 and 24.04: five after 1.9.1 had run, and two after the system's
  WebKitGTK had stored something in the same way. The folder also has 1.x's own files, which stay.
- On a Mac it is `WebsiteData`, and the cache is elsewhere: `WebKit` in `~/Library/Caches/dev.spwnd.aulora`. Other names
  beside that one don't count, because the system can keep something of 2.0 there.
- **These names are from 1.9.1 without anybody signed in.** A computer on which people used 1.x can have more, above all
  on Windows, where only `EBWebView` was seen.
- `update-client-id` and `pip-window.json` of 1.x belong to the device and say nothing about an account. They stay.
- While 1.x runs, nothing is removed, because it would write everything again. The desktop looks for what 1.x holds
  while it runs: a name on the session bus on Linux, a mutex on Windows, and an app with the same identifier on a Mac.
  On Linux it also looks for another process of the same person whose program is `aulora-desktop`, for a computer
  without a session bus. If neither can say, nothing is removed, and `Leftovers::where_they_are` tells the person what
  can still be there and where, so that they can delete it themselves.
- Whatever couldn't go is tried again at each start, after it is known who is signed in. The person hears it once,
  right after the deletion.
- On a phone each account has keys of its own in 1.x's storage, and the app removes those itself. `Places::web` only
  says there that 1.x was here, and nothing in it is touched.

People who never started 1.9.2 have neither file, and `is_unlisted` says so. What they wrote and never sent is then in the
old app's web view, which only 1.x can show. `OLDER` says how they get it: 1.9.2 over 2.0, open it once, and 2.0 again. Both
files are found at the next start.
