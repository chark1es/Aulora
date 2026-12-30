# People on the desktop

`aulora-desktop-people` draws the people of a workspace: who is there, a page about each, new conversations and the
channels to join. [`aulora-people`](../people/README.md) decides everything, also for the phones.

**Owner:** the desktop worker.

| Part | What it does |
| --- | --- |
| [`model`](src/model.rs) | The people of one account, for all tabs and windows. It carries out what the shared state wants |
| [`faces`](src/faces.rs) | Pictures of people, for every feature |
| [`members`](src/members.rs) | Everybody, in the sections of the server, or by name |
| [`person`](src/person.rs) | One of them, with a private note |
| [`begin`](src/begin.rs) | A new conversation |
| [`channels`](src/channels.rs) | Channels that somebody can see and hasn't joined |

| Route | Page |
| --- | --- |
| `people` | Everybody |
| `people/person/<id>` | One of them |
| `people/new/conversation` | A new conversation |
| `people/channels/all` | Channels to join |

The app calls `register` once. `aulora_feature::rescue` gets the notes that nobody could save before access ended, for
copying.

## A picture beside a name

```rust,ignore
// Once for each view, in the `Model` of its account:
let people = Model::of(&access, cx);
// Whenever the view shows others, and not while it draws:
people.update(cx, |people, cx| people.look(cx.entity_id(), users, cx));
// While it draws:
people.read(cx).face(&user, 9)
```

`face` is the uploaded picture, or the generated one until that is here and for people without one. An observer of the
model draws again when something is different. Call `look_away` when the view is gone.

`drawing` gives the same for an element of one's own, and `logo` the workspace's. The window's frame has both for every
server.

An uploaded picture comes from anyone, so it is decoded away from the interface and within the limits of
[`aulora-local-files`](../local-files/README.md). At most 4 load at a time, and 200 stay.

## Notes

A note is saved when somebody says so. Until then its words are in the account's sealed store, so a crash loses none.
