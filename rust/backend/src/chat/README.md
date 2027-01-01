# Chat

Messages in channels and conversations, threads, reactions, pins, read marks and typing. The wire
types are in [`chat.rs`](../../../crates/api/src/chat.rs). Who may do what comes from
[access](../access/README.md).

## Rules

- **Order.** Every message has a place, `seq`, in its channel, given out under a lock. Places follow the
  order of the commits, and times never go back within a channel. Sort and page by `seq`.
- **Text and emojis are sealed** as in 1.x: a text for its channel's ID, an emoji for its message's ID.
  Events, receipts, jobs and the audit log hold IDs only.
- **Deleting is final.** The text, files, reactions and mentions go. A marker without content stays, so
  that devices and search indexes forget it too.
- **Counts are never stored.** Unread messages and mentions are counted from the messages each time, up
  to 100. A thread's own numbers change with each reply and deletion.
- **An edit never goes over a text that its author hasn't seen.** A client says with `seen` which revision
  was changed, and another one is a conflict. Each edit moves the revision on, also within a millisecond.
- **Mentions** are settled when a message is sent. An edit names nobody new.
- **Nobody is told what was dropped** from a mention, or a hidden channel would show itself.

## Streams

| Stream | Content |
| --- | --- |
| `chat:<channel>` | A snapshot with the last 100 messages, then `message` with each new or changed one, threads included. Also carries the signal `typing` |
| `activity:<channel>` | What is unread, and nothing else. For the channels in a list. It also moves on when a message with replies is edited, for lists of threads. `chat.unread` returns the counts of up to 200 channels, each with the cursor to go on from |
| `user:<id>` | `read` and `threads`, when the same account has read something on any device |

Both streams of a channel are authorized before each batch. A burst of events about one message is read
once, and only its first event has content: new messages come in their own order, also to whoever was away
while one of them was changed.

**Search is on the device,** as [the architecture](../../../../docs/rust-redesign/architecture.md#backend-and-self-hosting)
says. `chat.archive` fills its index, `chat:<channel>` keeps it current, `chat.heads` says which channels have
something new for it, also an edit or a reply, and `chat.messages` checks each
result before it is shown. The server has no index of what people wrote.

## For other features

**Take part in every message.** Implement [`MessageHook`](hook.rs) and add it to your module with
`.message_hook::<Yours>()`. It runs inside the transaction of each message that is posted, edited or
deleted, and of each reaction. An error refuses the change. Keep it short, and enqueue a job for the rest.

| Feature | Use |
| --- | --- |
| Attachments | [Connected](../attachments/messages.rs), with `ATTACHMENTS`, which only one feature sets. A `Message` has only the IDs. `attachments.get` describes the files. Without such a feature nothing can be attached |
| Notifications | On `Posted`, enqueue a job. In the job, `recall` returns the message and whom it names, or `None` if it was deleted. Ask `readers_of` who may be told. `channels` and `categories` call the people there, and `here` only those who are online |
| Webhooks | `post` with `Post::Text`, as [webhooks](../webhooks/README.md) do. It never names anyone |
| Bots | They send the same commands as people, see [bots](../bots/README.md). A hook writes down what they may ask about |
| Calls, meetings | `post` with `Post::Line`, a kind of your own and the ID that it speaks of. Clients draw it. People can't edit or pin it |
| GitHub cards | Done, in [`github/cards.rs`](../github/cards.rs). The server never looks a link up by itself, because the title may be private. Another feature with cards can work the same way: store them by message ID, and emit an event of your own kind on `chat:<channel>` with IDs. It is passed on as stored |
| Licence | Count the author on `Posted` |
| Whoever deletes channels | Call `channel_deleted` in the same transaction. Nothing deletes channels yet |

Never log `body` or `emoji`, and never store them unsealed.

**An account that is deleted** keeps its messages, as shared history. The job `chat.forget` removes its
reactions, read marks and threads in steps. **A deleted channel** can't be read from the commit on, and
`chat.purge` removes its messages in steps. 1.x had no other retention for messages, so neither has 2.0.

**After a change of the root key** `messages.body` and `reaction_emojis.emoji` are sealed again, as the
module names them. That changes nothing for people, so no event goes out.

## The import from 1.x

[`import.rs`](import.rs) moves every row with its ID and time.

| 1.x | 2.0 |
| --- | --- |
| `messages` | `messages`, numbered in each channel by the exact time of 1.x. A deleted one comes as a marker without its text, pin, files, mentions and quote. If the message that one quotes is gone, only the quote goes. A reply without the first message of its thread stands in the channel |
| `mentionUserIds`, `broadcastDirectUserIds` | The second if it is there, else the first: as `mention_users` to show, and in `message_mentions` to count, without the author and without closed accounts |
| `reactions` | One `reaction_emojis` for each different emoji on a message, and one `reactions` for each person. Duplicates and those on deleted messages stay behind |
| `readStates` | `read_states`, at the same message. Counts are never stored, so `mentionCount` isn't needed |
| `threadParticipants` | Worked out from the replies and mentions, because 1.x hadn't kept the list from the beginning. The rows of 1.x say who hasn't seen a mention yet |
| `broadcastMentionJobs` | Nothing. `mention_everyone` and `mention_here` already say it |

Messages wait in `message_imports` until all of them are here. Then a few channels at a time are numbered,
connected and written, each message once. A run that stopped goes on with the next channels. A single
channel is never split, so one with a million messages is one transaction.

Hooks don't run for imported messages. Features that attach something to a message bring their own part.

## Decisions

- **A place instead of a time.** In 1.x a slow message could land before one that somebody had already
  read, and never counted as unread. The lock is short, and the messages of a channel
  wait for each other at its stream anyway.
- **`activity` beside `chat`.** One feed for the whole workspace would wake everyone for every message, and
  would tell people about channels that they can't see.
- **Emojis have rows of their own.** Postgres can't compare sealed values. This way a crowd's reactions cost
  one opened value for each emoji and not one for each person.
