# Notifications

What wakes people's devices: their preferences, their devices and the delivery. The wire types and the
rules for preferences are in [`notifications.rs`](../../../crates/api/src/notifications.rs).

## Send a notice

Call this in the transaction of what happened. If the transaction fails, nobody is woken.

```rust,ignore
notifications::notify(ctx, &Notice {
    kind: NoticeKind::Message,
    subject: message.clone(),          // the message, call, meeting or card
    channel: Some(channel.clone()),
    from: Some(author.clone()),        // never woken by it
    to: Audience {
        members: true,                 // everyone who has joined the channel
        people: mentioned,             // named by hand or through a role
        channels, categories,          // `#channel` and category mentions
        everyone, here,
        thread,                        // whoever unfollowed it hears only of their own name
    },
}).await?;
```

It adds one row and one job, takes no lock on other rows, and works out nobody yet. Without push settings
it does nothing. **Name generously:** each person is checked again just before their device is woken.

`withdraw(ctx, &subjects, None)` takes a notice back for everyone, and with `Some(&people)` for some.

| Feature | When | Call |
| --- | --- | --- |
| Chat | A message or a reply was posted | `Message`, from the fields of `Posted`. `members` is always true, `from` is the author. Nothing for a system message |
| Chat | Messages were deleted | `withdraw(ctx, messages, None)` |
| Calls | `Ringing(people)` | `Ring`, subject is the call, only `people` |
| Calls | `RingStopped(people)` | `withdraw(ctx, &[call], Some(people))` |
| Calls | `Ended { missed, .. }` | First `withdraw(ctx, &[call], None)`, then `MissedCall` for `missed` |
| Meetings | It is planned, changed or cancelled, it opens, or someone knocks | `Meeting`, with `people` and without a channel. Done, in [`meetings.rs`](meetings.rs) |
| Board | Someone is assigned or named | `Card`, with `people` and without a channel. Connected |
| Board | A comment on a card | `Card`, with `followers` that `told_since` doesn't name. Connected |
| Connected accounts | GitHub waits for someone's review | `Review`, with `people`. The subject is the entry of the queue. Connected |
| Connected accounts | An account has to be connected again | `Connection`, with `people`. The subject is the connection. Connected |
| Bots | They post messages | Nothing of their own: chat sends the notice |

Chat and calls are connected in [`hooks.rs`](hooks.rs), so they need no call of their own. Meetings and
the board call `notify` themselves.

**Who may see it** depends on the kind: `Message` needs `ReadHistory` in the channel, `Card` asks
`board::may_see_card`, `Review` and `Connection` ask whether it is still true, and the others need to see the channel, or without one to be a member. A meeting with a
narrower circle must name only the people in it.

## Who is woken

1. The people of the audience who have a device, without the author.
2. Not whoever is at one of their devices, because they see it there. A call rings everywhere. `@here` is
   only for those who are connected, not hiding it, and away from the device.
   **Who is there is written down at most every 3 seconds,** so somebody who has just closed the app still seems to be
   there. A wake that only this keeps back waits until 5 seconds after its notice, once. Then they are still there and it
   is dropped, or they are gone and it leaves. It stores nothing for that and asks no device.
3. The level, mute and broadcast setting of the channel, then of the workspace. Someone who is only in a
   mentioned channel hears of it by the settings of that channel. At the level `mentions` they hear what is
   meant for them. A message in a conversation, with one person or with a group, is, and one in a channel or a
   thread isn't. [`heard.json`](../../../crates/api/fixtures/heard.json) has a row for each case, and the clients
   are tested with the same one.
4. Do Not Disturb silences broadcasts and comments on cards that one follows, and more if the person
   wants that.
5. A reply in a thread that names nobody is only for those who follow it: they wrote in it, began it, were
   named in it or chose to. And for those who set this channel to `all`, which isn't the same as `all` for
   the workspace. Someone who unfollowed it hears only of replies that name them, directly or
   through a role. Being named makes them follow it again, which chat decides. Following is enough: nobody has to
   join a channel for one of its threads.
6. Someone who switched off reviews or lost connections hears nothing of those.
7. Whoever may see it at that moment.
8. Not whoever has read the message or seen the entry in "For you" meanwhile, on any of their devices.

**Everything of a channel is only for those who have joined it.** So whoever sets a channel to `all` joins it in the
same transaction, and somebody in a timeout, who can't join, can't choose that either. Whoever makes a channel is in it
from the start. When somebody leaves, or is removed, [`left`](preferences.rs) lets the channel follow the workspace
again. The levels `mentions` and `nothing` stay, or leaving would make a quiet channel louder.

## For you

[`for_you.rs`](for_you.rs) keeps what waits for someone beside the messages: missed calls, meetings, cards,
reviews, lost connections and notices about files. It works without any push settings.

- **An entry** has the kind, the ID of the thing, what happened last, who did it and when. There is one for each
  thing, and something new about it makes it unseen again. It has no title and no text.
- **Missed calls** of one person in one place are one entry with a `count`, so nobody can push everything else off
  another person's list. It counts from the last time that they looked. `calls::enter` also limits how often one
  person can make others' devices ring.
- **Put something there** with `wait_for(ctx, &Entry { .. }, &people)` in the transaction of what happened, beside
  `notify`. `withdraw` for everyone takes it away, such as with a deleted card or at the end of a meeting.
- **Rights** are asked each time that it is read, once for each kind of thing. So there is nothing to clean up
  when someone loses a board or a channel. After such a change the open lists are sent again.
- **Read it** as the snapshot of `for_you:<user>` or with `notifications.for_you`. Events are `entry`, `seen` and
  `list`. Nobody can follow another person's.
- **Seen** is `notifications.see_for_you`: some entries or all of them, and never what is newer than the time that
  the client names.
- **Limits:** the newest 200 for each person, for 90 days. `notifications.trim` removes the rest once an hour.
- **Not on it:** messages, which have marks of their own, someone at the door of a meeting, which its hosts see for
  as long as it lasts, and notes, which tell nobody anything.

## Delivery

One leased job for each notice writes down 100 people's devices, wakes those that are due, and goes to the
back of the queue. The row in `wakes` keeps a device from being woken twice.

- **At most once.** A wake is marked as sent just before its request. If the server stops there, or the
  connection breaks after the request has left, it isn't repeated. A crash can lose the wakes that are under
  way, which are 192 at most.
- **Nobody holds up the others.** Members name the addresses, and one can answer slowly on purpose. A job waits
  one second for its answers, and the others are written down when they come. One person has at most 8 wakes
  under way, and 8 rings. Rings have workers and places of their own.
- **Left alone:** an address in a browser or of UnifiedPush that gives no answer, or one after more than 3
  seconds, three times in a row, gets nothing for 15 minutes. One quick answer makes up for the slow ones.
- **Again** only after a certain failure: no connection, or 429, 500, 502 or 503 from the push service. The
  pause doubles from two seconds up to an hour, for at most 12 tries.
- **Gone** (404 or 410) removes the device. Other refusals drop the wake and are logged as a number.
- **The end:** a ring lasts 60 seconds and everything else a day.
- **The sweep** revives a job that gave up, and removes notices after 29 days and devices that weren't used
  for `DEVICE_RETENTION_DAYS` (180, and 0 keeps them).

## When a connection dies without a word

A laptop that falls asleep, or a phone without a network, doesn't say that it is gone. The server notices that after 75
to 105 seconds, and until then its owner seems to be at that device. So what was dropped only for that reason is kept in
[`silence.rs`](silence.rs) for two minutes.

- **The last sign of life decides:** any frame of the device, the answer to a ping, or its goodbye. Up to then its owner
  was there. When the connection ends, everything that came later is decided once more, 20 seconds later, by the same
  rules as always. So whoever has read it isn't woken, and neither is who is back by then.
- **Whoever had the app open for two seconds since** has seen what was waiting, and nothing of it is left. A device that
  only connects by itself says at once that nobody is there, and doesn't count.
- **No pile:** at most three wakes, one for each channel. The newest stands for the others there, and what names somebody
  or is only for them goes first. Everything else waits in the app, as always.
- **Bounded:** 20 for each person and 50,000 for all, which is about 10 MB. When it is full, the oldest go first.
- **Only in memory.** A restart of the server loses it, and then nobody is woken for those. Each server process keeps its
  own, so with several it works only if the one that delivered the notice also has the connection.

It asks no device anything, and stores nothing more in the database: a wake that is decided again is the same row.

## When a notice is over

[`hush.rs`](hush.rs) tells phones to take away what they still show, because it was read on another device or
taken back. Only a phone that was woken for it hears of it, and browsers never do.

- **What counts as read:** messages in a channel up to its mark, and replies in a thread up to the thread's.
  `withdraw` covers the rest: deleted messages, calls that stopped ringing, meetings and cards.
- **It says nothing:** the push has the kind `seen` or `ended` and a random ID. The phone then asks
  `notifications.seen`, which knows it for a week, and hides those notices. Asking twice does no harm.
- **Bundled:** it waits 10 seconds, and a phone gets one in 5 minutes at most. Only `ended`, for a call that
  stopped ringing, leaves at once.
- **Never in a pause:** the app tells the server its pause and its quiet hours with `notifications.device_quiet`.
  It gets one push when that is over. During Do Not Disturb the server looks again every 30 minutes.
- **Never twice:** nothing is sent again, whatever became of it. It is a best effort, and Apple drops some.
- **An older relay** answers 400, because it doesn't know these kinds. Then nobody gets one for a day.

## What leaves the server

A browser gets an empty push with a VAPID signature. The [relay](../../../../infra/push-relay/README.md)
gets its usual fields, with a random ID for this wake as `messageId` and `-` as `channelId`.

**From a notification to the right place.** A client asks its own server with `GetWake`:

- A phone names the wake. Any session of the same person may ask, so it also works after signing in again.
  The server knows it for 29 days, which is longer than push services keep a wake.
- A browser asks for the newest wake of its device. If that one is over, it gets the one before, because
  one notification may have replaced several. It keeps `Woken::wake` in the notification.
- `None` means that there is nothing to show any more. Then open the app where it was.

Push addresses come from people. They must be public https addresses, and a name that leads into the
server's network is never connected. They are sealed. Only for UnifiedPush can an operator list hosts that
may use HTTP and a private address.

**UnifiedPush has no relay.** A relay holds the keys of an app at Apple and Google, and here there are none: the push
server takes a wake from everybody who knows the address. So the server sends it like one for a browser, with the same
checks and limits: the name is looked up once and only that address is connected, no redirect is followed, one person
has at most 8 under way, and an address that is slow or silent is left alone. The phone gets JSON with `serverId`,
`messageId` (the wake), `kind` (`message`, `call`, `seen` or `ended`) and `channelId`, which is `-`.

- **With `keys` in the registration** it is sealed for that phone, as RFC 8291 has it for browsers, by
  [`aulora-web-push`](../../../crates/web-push/README.md). With VAPID keys the server also signs it. Some push servers
  take nothing else. They see who sends it and when, and always the same size. A browser gets an empty push, so there
  is nothing to seal, and its keys aren't kept.
- **Without keys** it is plain, and so it is for a phone that can't keep them.
- The keys are stored behind the address, in one sealed value. An address that comes again with other keys is the same
  phone.

| Variable | For |
| --- | --- |
| `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY`, `VAPID_SUBJECT` | Browsers, as in 1.x. The subject is the server's own address by default |
| `UNIFIEDPUSH_ENABLED` | On unless it says something else than `1` or `true` |
| `UNIFIEDPUSH_ALLOWED_HOSTS` | `host` or `host:port`, separated by commas. Without a port, only 80 and 443 |
| `PUSH_RELAY_URL`, `PUSH_RELAY_TOKEN`, `AULORA_SERVER_ID` | Phones of Apple and Google, as in 1.x. The relay may be inside of the network |

An owner can change the relay and `AULORA_SERVER_ID` in the app, and turn the relay off there. Every batch of
wakes reads [`administration::environment`](../administration/README.md) again, so a change counts for the
next one, also for wakes that are waiting for another try. The other variables belong to the deployment.

## For clients

- **Several accounts on one phone:** name the devices of the others at the same server in `beside`, and register one
  after the other. Each of them keeps the address then. Register anew without somebody who has left the phone, because
  the server may not have heard of it. Whoever isn't named loses the address, so nobody gets the pushes of the last
  owner. A push for several of them comes once, so ask `GetWake` for each.
- `POST /v2/push/device` at every start. A session has one device. An address belongs to the last session
  that registered it. Signing out removes the device.
- After a push of the kind `seen` or `ended`, and when the app opens, ask `notifications.seen` and hide those
  notices. Show nothing.
- `notifications.device_quiet` after registering, and whenever the pause, the quiet hours or the phone's time zone
  change.
- Decide about sounds, alerts and badges with `Effective` and `Dnd`, like the server.
- Unread counts are chat's. For a badge, add up its counts and leave out what `Effective` doesn't want.
- `user:<id>` has the event `notifications` with the channel's ID, or `null` for the workspace.

## Importing from 1.x

[`import.rs`](import.rs) does this.

| 1.x | 2.0 |
| --- | --- |
| `notificationPrefs` | `notification_preferences`. A `muteUntil` decades away is forever, and its level `nothing` is dropped. `hidden` and `pinned` belong to access |
| `devices` | `devices` without a session. It is woken once the device has signed in and registered again. An address that two had goes to the one used last |
| `notificationDeliveryClaims` | Isn't imported, so nobody is notified twice |
| Nothing | "For you" begins empty. 1.x didn't keep what would be in it |
