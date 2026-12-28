# Chat rules for clients

What every client has to decide in the same way about messages. Pure functions over the wire types of
[`aulora-api`](../api/src/chat.rs): no network, no storage, no views and no clock. The caller passes
in the time.

| Module | What it decides |
| --- | --- |
| [`track`](src/track.rs) | A list of neighbouring messages: what an event changes in it, how pages join it, and quotes |
| [`rights`](src/rights.rs) | What someone may send, edit, delete, pin and react to, and why not. The server checks again |
| [`mentions`](src/mentions.rs) | Whom a text names, and what to suggest while someone types a name |
| [`markup`](src/markup.rs) | Bold, italic, code, links and names in a text. It returns data and never HTML |
| [`unread`](src/unread.rs) | Badges, their spoken form, and where the unread messages begin |
| [`typing`](src/typing.rs) | Who is typing, and when to say so |
| [`text`](src/text.rs) | Which part of a text is prose, its length, and positions in UTF-16 |

## Use it

1. Make a `Track` from the window of a snapshot, one for the channel and one for each open thread.
2. Give it every `message` event of `chat:<channel>`. It takes what belongs to it, and also updates the
   quotes of a message that changed elsewhere.
3. Before you ask for another page, call `asked`. An event can arrive before the page that was read
   earlier, and the track then keeps the newer copy.

`Typist::until` is the server's time. Pass the server's time to `Typists`, not the device's.

## Differences from 1.x

A name counts as mentioned at the end of a sentence too: `Thanks @mira.` In 1.x the text was
highlighted there and nobody was told. `@everyone` and `@here` follow the server's rule exactly.
