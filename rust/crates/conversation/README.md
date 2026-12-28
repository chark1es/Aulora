# An open conversation

`aulora-conversation` keeps one channel or direct conversation current: its messages, its threads, what was
read, who is typing, and what someone is writing. It is the same for every client, and has no thread, clock,
network, file or view. The rules for single messages are in [`aulora-client-chat`](../client-chat/README.md).

**Owner:** the Android worker. Its behaviour is that of the web client's
[`room.rs`](../../web/features/chat/src/room.rs) and [`line.rs`](../../web/features/chat/src/line.rs), which
have been through several rounds with the real server. The web client still has its own copy.

| Part | What it does |
| --- | --- |
| [`Conversation`](src/conversation.rs) | One for each account and conversation. All views of it share it |
| [`Line`](src/line.rs) | A list of messages, and what changes in it: rows inserted, changed or removed |
| [`Shelf`](src/shelf.rs) | What the device keeps: messages, the search index and drafts |
| [`Post`](src/post.rs) | Messages on their way, one for each account |
| [`Index`, `Archives`](src/search.rs) | Fill the search on the device: first what each channel had since the last time, then its past, a page at a time |
| [`Talks`](src/talks.rs) | All open conversations of one account and its search, together with its store and connection. An app talks to this one |
| [`Drawer`](src/drawer.rs) | Does what `Talks` wants from the store, in the store's thread |
| [`nameable`, `named`](src/naming.rs) | Whom and what someone can name in a conversation, and what the names in a message stand for |
| [`Search`](src/search.rs) | One search field. The server is asked about every hit before it is shown |

## Use it

An app has one `Talks` for each account, where its `Accounts` is, and one `Drawer` beside that account's store.
Each call of `Talks` returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `jobs` go to `Drawer::run`, in the store's thread and in their order. What that returns goes to `Talks::back`.
3. `says` is for the views, in order. `Say::Rows` has the changes of one list.
4. `wake` says when to call `Talks::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` on to `Talks::told`. Views use a conversation through
`Talks::with`. `Talks::open` is for the first view of one, and `Talks::close` for the last. The rest of this
section is what `Talks` does with a single conversation.

Each call returns an `Out`. Do all of it before the next call:

1. `wants` says what to do, in order. Each `Want` names the call that takes its outcome.
2. `rows` says which rows differ. A `Key` has the message's ID, its `seq`, and a revision that is another one
   whenever the row looks different. Follow the changes in order. All rows that aren't named stay as they are.
3. `wake` says when to call `tick`. It replaces the last one, also with none.

Pass on every `Told::News` of the account to `hear`. It takes what belongs to its stream, and the state of the
connection. `Question::give` and `Act::give` hand the right type to `Accounts::ask` and `Accounts::change`.

Scroll position, selection and caret belong to the view. A view tells what it shows with `look`, by a number of
its own, and calls `hide` when nobody can see it any more. While the top or the end of the list is near, call
`near_start` or `near_end` after each layout.

`Shelf` and `Post` work on the account's store and can live in its thread. Between `Post::due` and `Post::left`
nothing is handed out again, so the connection can be in another one.

## What it holds to

Each of these has a test, because each went wrong once:

- The mark of what was read moves only to a message that was in view for half a second, and only once it is
  known where the person left off.
- What was missed while away isn't read out as new.
- One message of a conversation is on its way at a time, also after the server refused one.
- A stream that is only delayed costs nobody anything. When access ends, everything goes at once, on screen and
  on the device, and `Want::Rescue` hands over the words that nobody received. Offer them for copying, once.
- An answer that is older than an event doesn't undo it, and a late page doesn't join another list.
- An edit, and the message that a draft replies to, are there again after a restart. If the message was deleted
  meanwhile, the words come back through `Want::Rescue`. The device keeps only the ID of a quoted message.
- The store waits for each archive page that it handed out. `Fill::Save` gives it back when the connection
  ends, or the index would never go on.

## Not in here yet

Attachments are only IDs: `client-files` will know the rest. The list of threads that someone follows, and the
counts of unread messages for the list of channels, belong to the account and not to one conversation.
