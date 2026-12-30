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
| [`Talks::recent`](src/talks.rs), [`codes`](src/codes.rs) | The emojis that someone used last, from the store of the account, and `:codes:` while they write. The list and the picker are in [`aulora-client-emoji`](../client-emoji/README.md) |
| [`Talks::post`](src/talks.rs) | The outbox for the commands of every other feature. They leave with the messages, and in the order of their stream |
| [`Drawer`](src/drawer.rs) | Does what `Talks` wants from the store, in the store's thread |
| [`nameable`, `named`](src/naming.rs) | Whom and what someone can name in a conversation, and what the names in a message stand for |
| [`offering::Naming`](src/offering.rs) | What a field offers while someone writes a name. Comments on cards and notes use it too |
| [`Added`, `Going`, `Picked`, `About`](src/files.rs) | Files in messages: on their way to the server, what is known of them there, and their bytes on the way back |
| [`Search`](src/search.rs) | One search field. The server is asked about every hit before it is shown, and what comes, changes or is deleted after that is so in the results too |

## Use it

An app has one `Talks` for each account, where its `Accounts` is, and one `Drawer` beside that account's store.
Each call of `Talks` returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `jobs` go to `Drawer::run`, in the store's thread and in their order. What that returns goes to `Talks::back`.
3. `says` is for the views, in order. `Say::Rows` has the changes of one list.
4. `wake` says when to call `Talks::tick`. It replaces the last one, also with none.
5. `reads`, `parts` and `frees` are about files. See below. An app without files ignores them.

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
  known where the person left off. What they read on another device counts here too.
- The messages that are kept have no gaps. A page after a jump into the past joins them only if it touches them.
- An answer never undoes an event that came before it, also in the list of pins. Of several questions for the
  same list only the last one counts, and none that was asked before a snapshot.
- What was missed while away isn't read out as new. Neither is what goes to a list that nobody has in front of them:
  a reply is read out in its open thread, and not in the channel.
- One message of a conversation is on its way at a time, also after the server refused one.
- A stream that is only delayed costs nobody anything. When access ends, everything goes at once, on screen and
  on the device, and `Want::Rescue` hands over the words that nobody received. Offer them for copying, once.
- A conversation that is still on screen is there again once its channel is. The server says nothing of that, so
  `Talks` asks for it when the list of channels has changed, and by itself with longer and longer pauses. Until
  the first snapshot it stays closed. The views tell nothing anew: their threads and pins come back too.
- That is also so for a channel that nobody has open. `Talks` hears it when the stream with its unread messages ends,
  or finds it once the whole list of channels is here. `Say::Rescue` can name a channel without a view.
- Words that can't be read aren't none. A draft is written only once it was read, and what someone typed before that
  joins it. When access ends, words that can't be read are looked for three more times. After that they go too, and
  `Say::Tell` says that something may have been there. What others wrote goes at once.
- What couldn't be written on the device is said, kept in memory and tried again. Show `Talks::trouble` for as long as
  it is there. A store that can't be read after a long time offline is never taken for an empty one.
- An answer that is older than an event doesn't undo it, and a late page doesn't join another list.
- An edit, and the message that a draft replies to, are there again after a restart. If the message was deleted
  meanwhile, the words come back through `Want::Rescue`. The device keeps only the ID of a quoted message.
- The store waits for each archive page that it handed out. `Fill::Save` gives it back when the connection
  ends, or the index would never go on.

## Files in messages

Nothing in here ever holds a whole file.

**Adding one.** `Talks::add` shows it at once, while the app copies it or gets it from elsewhere. Then
`Talks::picked` hands in its size and `source`, a text that only the app reads, such as the name of its copy.
`Talks::lost` says that it couldn't be had. From there on:

1. For each of `Step::reads`, read these bytes of the source away from the main thread, and call `Talks::read`.
   Give nothing if the source isn't there any more.
2. `Say::Added` means that `Talks::added` and `Talks::waits_for` say something else than before.
3. `Step::frees` names sources that nobody needs any more. After a start wait for `Say::Sources`, and delete
   every copy that isn't in `Talks::sources`.

**One that may say where it was taken.** Clean photos and films with `aulora-client-clean` before `picked`. If that
can't be done, call `Talks::ask_about` instead. The file stays with `Going::Asks`, also after a restart, and nothing of it
leaves before the person has answered: `Talks::send_anyway`, or `Talks::remove`. Whoever presses Send meanwhile keeps
their text. So ask `Talks::press_send` first: it names the file that needs the focus, and remembers the wish. `Say::Send`
comes after the last answer, and then the app sends as usual. Three things take the wish back: a change of the text, a
second press on Send, and `Talks::take_back`, for Escape on the question. After that they press Send again.

**Sending.** A message can be sent before its files are there. It waits for them, also after a restart, and
stays at the end of `unsent`, while later messages go ahead. It only gets into the outbox with a connection and
with all of its files. If a file failed, or was still being prepared when the app ended, the message says which.
Then offer to choose that one again (`picked`), to go without it (`remove`), or to discard the message.
The source is needed until the server has the message, not only the file: the server gives up a file that no message
has used for a day. If it then refuses the message, the file goes up again by itself, and the message leaves under a new ID.

**Showing one.** Call `Talks::describe` for the files of messages that come into view, and ask `Talks::file`
after `Say::Files`. `Talks::load` brings a file, or its small picture, in parts of at most 4 MiB. The next part
is only fetched after `Talks::wrote`. The addresses of the server end after minutes, which is seen to in here.

**When the system stops the app,** call `Talks::pause`. No new part leaves, and one that breaks off isn't a
failure. `Say::Rested` says that everything is written down. `Talks::is_busy` says whether anything is on its way.

## Not in here yet

The list of threads that someone follows, and the
counts of unread messages for the list of channels, belong to the account and not to one conversation.
