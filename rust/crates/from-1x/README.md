# What 1.x has left

`aulora-from-1x` reads the workspaces, the unsent messages and the choices that the 1.x app writes for 2.0. The desktop app and the
phones use it. [The contract](../../../docs/rust-redesign/client-handoff.md) says what is in the files and where.

**Owner:** the desktop worker.

| Call | What it does |
| --- | --- |
| `Places::of_this_person()` | Where 1.x keeps its files on a computer. A phone fills in `data` itself |
| `Past::open(folder, places)` | Reads both files. `folder` is one of the app's own. Call it away from the interface |
| `workspaces()`, `is_unlisted()` | Where somebody can sign in again, by name. Or that they have to know the address |
| `arrived(address)` | Somebody is signed in there now, so it isn't offered any more |
| `work()` | Everything unsent, for someone who isn't signed in. It can only be copied |
| `work_of(user)` | What this person wrote |
| `unowned()` | What 1.x knew no owner of. It belongs to no account and can only be copied |
| `theme()`, `voice()`, `sounds()` | What somebody chose for this device. Never put it over a choice that was made in 2.0 |
| `was_blurred()` | Whether their room was blurred in calls. 1.x says the same for a picture of their own, which stays there |
| `chosen(part)` | 2.0 has saved this, or has a choice of its own. Until then it is offered again after each start |
| `done(key)` | Somebody has taken it over, or doesn't want to see it any more |

## What to hold to

1. **Never send any of it.** Put it into a conversation's draft when somebody asks for that, and let them send it.
2. **`Uncertain` can have arrived.** `State::words` says so. Show that beside the text. The list can also be older than
   the last minutes of 1.x, so anything in it can have been sent since. Never say that nothing was.
3. **Change nothing in 1.x's folder,** so that going back works. Our own file has keys and addresses, and no word of a
   message.
4. **Ask `work_of` after every sign-in.** The person's ID is the same in 2.0. The address in `server` isn't: 1.x talked to
   another one than that of the workspace.

People who never started 1.9.2 have neither file, and `is_unlisted` says so. What they wrote and never sent is then in the
old app's web view, which only 1.x can show. If they go back and 1.x gets updated, the list is found at the next start.
