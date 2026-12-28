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
- **Mentions** are settled when a message is sent. An edit names nobody new.
- **Nobody is told what was dropped** from a mention, or a hidden channel would show itself.

## Streams

| Stream | Content |
| --- | --- |
| `chat:<channel>` | A snapshot with the last 100 messages, then `message` with each new or changed one, threads included. Also carries the signal `typing` |
| `activity:<channel>` | What is unread, and nothing else. For the channels in a list. `chat.unread` returns the counts of up to 200 channels, each with the cursor to go on from |
| `user:<id>` | `read` and `threads`, when the same account has read something on any device |

Both streams of a channel are authorized before each batch. A burst of events about one message is read
once, and only its last event has content.

**Search is on the device,** as [the architecture](../../../../docs/rust-redesign/architecture.md#backend-and-self-hosting)
says. `chat.archive` fills its index, `chat:<channel>` keeps it current, and `chat.messages` checks each
result before it is shown. The server has no index of what people wrote.

## For other features

**Take part in every message.** Implement [`MessageHook`](hook.rs) and add it to your module with
`.message_hook::<Yours>()`. It runs inside the transaction of each message that is posted, edited or
deleted, and of each reaction. An error refuses the change. Keep it short, and enqueue a job for the rest.

| Feature | Use |
| --- | --- |
| Attachments | Set `ATTACHMENTS`. On `Posted`, check that the author may use each upload in this channel and bind it to the message. On `Deleted`, release them. Until such a hook exists, nothing can be attached. A `Message` has only the IDs, so describe the files in a query of your own, and call `message_changed` when a thumbnail is ready |
| Notifications | On `Posted`, enqueue a job. In the job, `recall` returns the message and whom it names, or `None` if it was deleted. Ask `readers_of` who may be told. `channels` and `categories` call the people there, and `here` only those who are online |
| Webhooks | `post` with `Post::Text`. Check the secret and the limit first. The author needs a row in `users`, and isn't a member. It never names anyone |
| Bots | `send` checks the rights of the bot and does everything that `chat.send` does |
| Calls, meetings | `post` with `Post::Line`, a kind of your own and the ID that it speaks of. Clients draw it. People can't edit or pin it |
| GitHub cards | Done, in [`github/cards.rs`](../github/cards.rs). The server never looks a link up by itself, because the title may be private. Another feature with cards can work the same way: store them by message ID, and emit an event of your own kind on `chat:<channel>` with IDs. It is passed on as stored |
| Licence | Count the author on `Posted` |
| Whoever deletes channels | Call `channel_deleted` in the same transaction. Nothing deletes channels yet |

Never log `body` or `emoji`, and never store them unsealed.

**An account that is deleted** keeps its messages, as shared history. The job `chat.forget` removes its
reactions, read marks and threads in steps. **A deleted channel** can't be read from the commit on, and
`chat.purge` removes its messages in steps. 1.x had no other retention for messages, so neither has 2.0.

**Rotating keys** has to re-seal `messages.body`, under `Context::message(channel_id)`, and
`reaction_emojis.emoji`, under `reaction` with the message ID. Both tables have a stable `id` for the sweep.

## Tables for the import

Every row of 1.x has a place here. IDs and times of messages and reactions stay.

| 1.x | 2.0 |
| --- | --- |
| `messages` | `messages`. Give each a provisional negative `seq`, and number them in `finish` by time and ID, for each channel. Connect `thread_id` and `reply_to` there too, count the replies again without deleted ones, and fill `chat_channels`. A deleted message comes without its text, pin, files and mentions |
| `mentionUserIds`, `broadcastDirectUserIds` | The second if it is there, else the first: as `mention_users` to show, and one row each in `message_mentions` to count, without the author |
| `reactions` | One `reaction_emojis` for each different emoji on a message, found by opening it, and one `reactions` for each person. Leave duplicates and the reactions of deleted messages |
| `readStates` | `read_states`, with the `seq` of `lastReadMessageId`. `mentionCount` is counted again |
| `threadParticipants` | Rebuild from the replies and mentions. If `mentioned` is false, set `seen_seq` to `mentioned_seq`, or the badge would light up for old mentions |
| `broadcastMentionJobs` | Nothing. `mention_everyone` and `mention_here` already say it |

## Decisions

- **A place instead of a time.** In 1.x a slow message could land before one that somebody had already
  read, and never counted as unread. The lock is short, and the messages of a channel
  wait for each other at its stream anyway.
- **`activity` beside `chat`.** One feed for the whole workspace would wake everyone for every message, and
  would tell people about channels that they can't see.
- **Emojis have rows of their own.** Postgres can't compare sealed values. This way a crowd's reactions cost
  one opened value for each emoji and not one for each person.
