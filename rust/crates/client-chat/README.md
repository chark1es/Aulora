# Chat rules for clients

What every client has to decide in the same way about messages. Pure functions over the wire types of
[`aulora-api`](../api/src/chat.rs): no network, no views and no clock. The caller passes in the time.
Only [`outbox`](src/outbox.rs) uses the [store](../storage/README.md), and it too is handed in.

| Module | What it decides |
| --- | --- |
| [`track`](src/track.rs) | A list of neighbouring messages: what an event changes in it, how pages join it, and quotes |
| [`kept`](src/kept.rs) | Which part of a channel a device has without gaps, and which page makes it longer |
| [`pins`](src/pins.rs) | The list of pinned messages: how its pages and events join, in any order |
| [`rights`](src/rights.rs) | What someone may send, edit, delete, pin and react to, and why not. The server checks again |
| [`authors`](src/authors.rs) | What to call bots and webhooks, which the directory of people doesn't know, and when to ask |
| [`mentions`](src/mentions.rs) | Whom a text names, and what to offer while someone types a name |
| [`markup`](src/markup.rs) | Bold, italic, code, links and names in a text. It returns data and never HTML |
| [`document`](src/document.rs) | Headings, lists, boxes to tick, quotes and code in a longer text, such as a note |
| [`rows`](src/rows.rs) | The same as rows of a list, for apps that only draw what is in view |
| [`here`](src/here.rs) | Who is in a channel, by their highest role that is shown separately |
| [`unread`](src/unread.rs) | Badges, their spoken form, and which count is newer |
| [`typing`](src/typing.rs) | Who is typing, and when to say so |
| [`outbox`](src/outbox.rs) | How an unsent message, or any other command, is stored, which one leaves next, and what an answer means. A reply that goes to the channel too is one operation, and its copy leaves once the server has it |
| [`order`](src/order.rs) | What a move makes of the channels and their categories |
| [`by_id`](src/by_id.rs) | Nothing: it keeps something for each ID, in less code than a `BTreeMap` for each type |
| [`coming`](src/coming.rs) | Lists that come in pages: what was heard of them meanwhile, and whether all of them are here |
| [`merge`](src/merge.rs) | A text that two people change at once: one text of both, and where the caret goes. `joined` says if two changes exclude each other: use it for whatever is sent without somebody reading it first |
| [`text`](src/text.rs) | Which part of a text is prose, its length, and positions in UTF-16 |

## Use it

1. Make a `Track` from the window of a snapshot, one for the channel and one for each open thread.
2. Give it every `message` event of `chat:<channel>`. It takes what belongs to it, and also updates the
   quotes of a message that changed elsewhere.
3. Before you ask for another page, call `asked`. An event can arrive before the page that was read
   earlier, and the track then keeps the newer copy.

`Typist::until` is the server's time. Pass the server's time to `Typists`, not the device's.

## Send messages

Keep one `Outbox` for each account. A message goes to the store first, with `outbox::save`, and from
there to the connection:

1. `due` says what has to leave now. Call it once online, after each answer, whenever the store has
   written something, and after the time that `again` gives.
2. `outbox::send` gives it to the connection: `Connection::transmit`, or `check` if `Next::check` says
   so. It left if that returned any effect. If it didn't, `send` stops, or a later message would come
   first.
3. Give `News::Done`, `Failed` and `Absent` to `answered`. If it returns true, show `unsent` again.
   Then begin at 1, whatever it returned.

One message of each conversation is on its way at a time. That costs a round trip for each message
when many wait, and nothing for someone who types. It is the only way to keep the order when the
server refuses one and could take the next.

## Other commands

`outbox::post` stores any other command. `Posting::draft` or `Posting::words` names the draft that it
takes along in the same step: `words` is for whoever can't wait for a revision, and takes the draft
only if it still says exactly this. If somebody other than the server can refuse the work later, such as
GitHub, `Posting::keeps` names a stream. The words are there from the moment in which the outbox lets go
of them, or has no room for them, and whoever posts has to remove them from there.

## Differences from 1.x

A name counts as mentioned at the end of a sentence too: `Thanks @mira.` In 1.x the text was
highlighted there and nobody was told. `@everyone` and `@here` follow the server's rule exactly.
