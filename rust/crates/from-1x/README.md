# What 1.x has left

`aulora-from-1x` reads the workspaces and the unsent messages that the 1.x app writes for 2.0. The desktop app and the
phones use it. [The contract](../../../docs/rust-redesign/client-handoff.md) says what is in the files and where.

**Owner:** the desktop worker.

| Call | What it does |
| --- | --- |
| `Places::of_this_person()` | Where 1.x keeps its files on a computer. A phone fills in `data` itself |
| `Past::open(folder, places)` | Reads both files. `folder` is one of the app's own. Call it away from the interface |
| `workspaces()`, `is_unlisted()` | Where somebody can sign in again, by name. Or that they have to know the address |
| `arrived(address)` | Somebody is signed in there now, so it isn't offered any more |
| `work()` | Everything unsent, for someone who isn't signed in. It can only be copied |
| `work_of(user)` | What this person wrote, and what 1.x knew no owner of |
| `done(key)` | Somebody has taken it over, or doesn't want to see it any more |

## What to hold to

1. **Never send any of it.** Put it into a conversation's draft when somebody asks for that, and let them send it.
2. **`Uncertain` can have arrived.** `State::words` says so. Show that beside the text.
3. **Change nothing in 1.x's folder,** so that going back works. Our own file has keys and addresses, and no word of a
   message.
4. **Ask `work_of` after every sign-in.** The person's ID is the same in 2.0. The address in `server` isn't: 1.x talked to
   another one than that of the workspace.

People who never started 1.9.2 have neither file. `is_unlisted` says so, and then their old app still has everything.
