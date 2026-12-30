# Desktop client: plan

Written 28 December 2026. It connects the shell of M1 to the 2.0 server. Where it disagrees with
[the architecture](architecture.md), the architecture wins. The files screens have
a plan of their own and build on slices 1 to 3.

## Who decides what

| Part | What it holds | Knows about |
| --- | --- | --- |
| [`aulora-api-client`](../../rust/crates/api-client/README.md) | One connection, signing in, addresses | Nothing else. No network, no storage |
| `aulora-client-chat` | The rules for messages | The wire types |
| [`aulora-storage`](../../rust/crates/storage/README.md) | One account's data on this device, sealed | The disk and the key store |
| **`aulora-account`** | Everyone who is signed in here: their connections, stores and sign-ins, and the lists of their workspaces | The three above |
| `aulora-ui-gpui` | Windows, tabs and the feature contract | No network and no account |
| `apps/desktop` | Joins the two | Everything |

Phones use the same `aulora-account`. It has two halves:

- **What to do.** It gets told what happened and answers with what to do about it, like
  `aulora-api-client`. It has no thread, clock or file, so all of it runs in tests.
- **Doing it.** A thread for the network and one for each store. The app passes in what differs between
  systems: whom to trust, where the key store is, and the folder.

## Rules that every slice keeps

- **An account is an address and a person.** Two people on one server are two accounts, and each has its
  own connection, store and place in the column. Nothing of one is ever sent or shown as another.
- **Passwords and tokens** are a `Secret` from the field to the request. Tokens rest only in the key
  store of the system. Without one, someone stays signed in until the app ends, and the app says so.
- **Signing out** has one order. The connection ends first, so nothing is sent any more. Then the store
  is marked, the server ends the session, and key and data go. If the server can't be told, the app says
  that the session is still there. If something unsaved or unsent would be lost, it asks before the first
  step. From the yes on, nobody can write there and nothing leaves, while the app looks once whether they
  have agreed to all of it. If not, everything goes on where it was, and it asks again.
- **Logging out of the computer** loses nothing, on Linux as well. Slice 1 asks through the desktop portal
  or the session manager, with a time limit, and keeps drafts on disk in any case. Until that works, nobody
  uses a real account.
- **Lost access** takes everything with it at once: views, cached messages, search, drafts, unsent
  messages. Only `News::Closed` means that. `News::Delayed` never does.
- **What is on screen says how old it is.** Cached content shows before the server answers. While offline
  a line says so.
- **Every window** shows the same models. Selection, scroll position and caret belong to the tab.
- **The sample** opens only in tests and in the runs that record a trace. Nobody can reach it otherwise.

## Slices

Each one is a PR with tests for refusal, retry, two windows, a restart and access lost in the middle.

| | What someone sees at the end | Needs |
| --- | --- | --- |
| **0. Groundwork** | The composer grows with its text, with Shift+Enter for a new line. Password fields. Servers can go and change places. Nothing is connected yet | M1 |
| **1. Accounts** | Nothing new on screen. `aulora-account` signs in to a server and stays connected, in tests and against the real server in CI | 0, the shared parts below |
| **2. Connect and sign in** | The first start asks for a server's address. Then password, second factor or a provider in the browser, also registering and a new password. After a restart one is still signed in. Several servers stand in the column. Settings list the signed-in devices and end them. Signing out | 1 |
| **3. Workspace** (built) | The real name of the workspace, its categories, channels and conversations with their counts, current while others change them. Someone who is not in the workspace gets the way in: invite, request, or joining | 2 |
| **4. Reading** (built) | A channel with its messages, older ones on the way up, threads, who is typing, where the unread ones begin. Cached content at once and offline | 3 |
| **5. Writing** (built) | Send, answer, edit, delete, react, pin, mention. Drafts and unsent messages survive a crash. The question about unsent messages when quitting goes away | 4 |
| **6. Finding** (built. Jump offers only people one has a conversation with, and the section People has everybody) | Search over all that one may read, Jump to people and channels, links to messages | 4 |
| **7. Notices** | System notices and badges, with do not disturb and the choices for each channel. For you | 4 |
| **8. The rest of the account** | Profile, picture, status, second factor, providers, workspace settings that a member has | 3 |

4 to 8 can run beside each other once 3 is done, except 5 and 6, which need 4. Files, boards, notes and
calls start after 3 as well.

## What a feature gets

This is the contract for other packages. A feature is a crate on top of `aulora-ui-gpui`, as
[its README](../../rust/crates/ui-gpui/README.md#adding-a-feature) says, and of
[`aulora-feature`](../../rust/crates/feature/README.md), which gives a `Host` its account. That README has
the whole of it, with examples:

| | |
| --- | --- |
| `host.server(cx)` | Which account the tab belongs to. It stays the ID in links and layouts |
| `host.account(cx)` | That account, or `None` once it has gone. Everything below hangs from it |
| `follow(stream, from)` | A stream of the live connection, as events in the interface's thread. Dropping the handle ends it. Tabs on one stream share it |
| `ask(query)` | One question, as a task. Dropping it drops the answer |
| `change(command)` | A change with an ID of its own, sent again until there is an answer. Lost if the app ends |
| `post(stream, command, draft)` | The same through the outbox, for what has to survive a crash |
| `store(work)` | Runs `work` on the account's store in its own thread, and brings the result back. Never wait for it while drawing |
| `workspace(cx)` | Channels, roles and names, and what the person may do |
| `upload`, `put` and `fetch` | Files, with progress and a way to stop |
| `run` and `hear` | `Accounts` itself, for the crates that all native apps share |

Three duties come with it:

1. **Share the model.** Two tabs on one object use one model. `share` keeps it by account and object, and
   lets it go with its last tab.
2. **Forget at once.** `follow` tells when access to a stream is gone. Close the content in the same
   update, and offer what the person wrote for copying.
3. **Say what isn't saved,** with `Screen::unsaved` and `Screen::draft`. The shell asks before a tab, a
   window, the app or the account goes.

The unsaved changes of a document are a draft in the store, with up to 1 MiB each. One operation can have
256 KiB, because the server takes no larger request. A larger change is uploaded first, and the operation
names the upload.

## Shared parts that exist elsewhere

They are written for one client and belong to all. They should move, and not be written again.

| From | What | To |
| --- | --- | --- |
| Android, `src/client/account.rs` | `Account`: drives one `Connection`, asks and asks again | `aulora-account` |
| Android, `src/client/lists.rs` | `Lists`: channels and conversations of a workspace, from three streams | `aulora-account` |
| Android, `src/client/mod.rs` | `Kept`, `Saved`, `Ask`, `Do`, `Event`, `Timer`, `Tickets`, `Now`, `Chance`, and the half of `Client` that keeps the list of accounts. `Place` and the screens stay | `aulora-account` |
| Android, `src/client/enter.rs` | From an address to a session. It has to take values instead of `view::Typed`, and its `view` stays | `aulora-account` |
| Android, `src/net/server.rs` | Requests and the socket, over `rustls`. Whom to trust becomes a parameter, and `Refusal` moves with it | `aulora-account` |
| Web, `features/chat/src/outbox.rs` | How an operation is written into the outbox, and in which order the store and the connection are asked. The signals stay | `aulora-account` |

Row numbers for Android's lists (`numbers`, `number_sessions`) are for its `RecyclerView` and stay there.

The key stores stay apart: Android seals one file with a key that never leaves the phone, and a computer
has a store for small secrets. Windows takes 2,560 bytes for each entry, so there every account has its own.

## Open

- **One column for two people on one server.** They get the same name and monogram there. The proposal is
  the person's picture in the corner of the tile, and only then.
- **Proxies and private certificates.** The proposal is the system's own list of authorities, so that a
  company's certificate works as in the browser, and the proxy that the system names.
