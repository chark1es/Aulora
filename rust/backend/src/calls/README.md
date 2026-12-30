# Calls

Who is in a call, who is being rung, and the way into its LiveKit room. All media goes through
[LiveKit](livekit.rs). Without it there are no calls, and the server doesn't announce `calls`.

## How it works

- **One call for each channel.** Voice channels and conversations have calls. A unique index makes
  two people who start one at the same moment meet in the same call.
- **One seat for each person,** on one device and one sign-in. Every entry gets a higher
  generation, and requests name the generation that they speak for. The LiveKit identity is
  `<random>#<generation>`, because guests see it and may not learn anyone's account. A late request or an
  old token therefore never affects a newer seat.
- **A seat is the proof of access.** [`rights`](store.rs) is the whole rule for who may be in a call
  and what they may send. It is asked for each entry and each grant. When anything about access
  changes, `Cleanup::access` asks it again for every seat, in the same transaction as the change.
- **Endings are kept until LiveKit has confirmed them.** A seat that ends leaves a row in
  `call_evictions`. A job then calls `RemoveParticipant`, which also refuses the tokens, for people
  who aren't connected too.
- **LiveKit says who is there.** [`rooms::check`](rooms.rs) compares one room with the database and
  corrects both. Commands, webhooks and the sweep every 30 seconds all end there, so it doesn't
  matter if a webhook comes twice, late or never.

Clients follow the stream `calls`, send commands, and get their token with the query `calls.grant`.
Who speaks and how good a connection is they learn from LiveKit, as in 1.x.

| What | When |
| --- | --- |
| Ringing ends | after 60 seconds |
| One person makes others ring | 10 calls at once, then 3 a minute. Beyond that a call starts and rings nobody, and `Call::unrung` says so to whoever started it. A voice channel is not counted |
| Someone alone is disconnected | after 5 minutes, or `AULORA_CALL_ALONE_TIMEOUT_SECONDS` |
| A seat that LiveKit doesn't have is freed | after 75 seconds, at the next sweep |
| A call ends because LiveKit doesn't answer | after 5 minutes, if no app is connected to it either |
| A token works | for 10 minutes. LiveKit accepts it for one minute longer |
| An ended call is forgotten | after 5 minutes |

**Who can hear somebody,** and by which condition, is in one table for all clients in the README of
[`client-calls`](../../../crates/client-calls/README.md#who-can-hear-you).

**One share at a time.** The newest one wins. `calls.share` begins or ends a share by a name that the client makes
up, and nothing else says anything about it. So a share can be said again until there is an answer, and muting never
takes the screen back. The answer says whether it runs. A client may never see itself as the `sharer`, because the
stream leaves out states in between. So its own row keeps the name of its newest share, in `share`: if that is
the one that it sends and somebody else is the `sharer`, or nobody, that share is over.

**Codecs.** Each client says what it can show when it enters, in `decodes`. Every [`Call`](../../../crates/api/src/calls.rs)
has the `codecs` that all of them share, and it changes as people come and go. VP8 is always in it, also for a
client that says nothing. A client that finds out later that it can show less says so with `calls.set_decodes`, as a
phone does when it opens a shared screen. Nothing is in it that `LIVEKIT_VIDEO_CODECS` leaves out, because LiveKit would refuse it. With
a LiveKit of your own, name the video codecs of its `enabled_codecs` there. H.264 is never in the list, whatever a client
or the setting says, because not every app can show it.

## When this server can't reach LiveKit

Media can still flow, because the apps have connections of their own. So the server asks them:

1. After a minute without an answer, `report` is set in each [`Call`](../../../crates/api/src/calls.rs).
2. Each app that is connected to LiveKit sends `calls.report` now and once a minute. Only these reports are
   written, and only during such an outage.
3. After four more minutes, whoever hasn't reported for 150 seconds loses their seat. If nobody has,
   the call ends as `lost`. Otherwise it goes on for as long as someone reports.
4. **Someone who may no longer listen** can't be put out meanwhile. After 30 seconds the others get a new
   room, for which that person has no token. This needs only the apps' own connections.

An app that doesn't know `calls.report` counts as gone. Ending is the safer answer there: the server
couldn't tell a call from an empty room, and nobody could be put out of it.

The fourth rule holds without an outage too: LiveKit can answer everything else and fail only at putting
someone out. How long that takes is counted from the first time that it was asked, and it is forgotten only
once it is done or the call has left that room.

## What LiveKit needs

The server reads `LIVEKIT_API_URL`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET` and `LIVEKIT_URL`, which is
the site's `/livekit` by default. The relay uses `TURN_URLS`, `TURN_SECRET` and `TURN_TTL_SECONDS`.

LiveKit itself needs two settings:

```yaml
token_revocation:
  enabled: true
  ttl: 11m10s # longer than a token can work
webhook:
  api_key: aulora # the name of the shared key
  urls: ["http://server:38200/v2/calls/livekit"]
```

`rust/deploy` sets both, and this too:

- **`room.enabled_codecs`** without H.264 and H.265, because not every app can show them. VP8 and
  `video/rtx` have to be there. `LIVEKIT_VIDEO_CODECS` is the part that an operator may change.
- **`rtc.stun_servers`** names the app's own machine, where nobody answers. An empty list makes LiveKit send
  every app to Twilio and Google, and it has no way to name none. `LIVEKIT_STUN_SERVERS` changes that. With
  `rtc.use_external_ip` LiveKit asks these servers itself, so that is on only without `NODE_IP` and with
  a server that the operator chose.
- **An address that apps can reach.** Otherwise calls connect and stay silent, so [address.rs](address.rs) turns
  them off as if there were no LiveKit: when the bundled one has neither `NODE_IP` nor `LIVEKIT_STUN_SERVERS`,
  and as long as LiveKit names its own container. The server asks it before it lets anyone in.
- **One network interface.** LiveKit opens its UDP port on each one, names all of them with the same address, and
  then uses one by chance. If it's another than the one where that address leads, calls are silent until the
  next start. Ours takes the one with the default route, because Docker forwards ports there. A LiveKit of
  your own on a machine that also has Docker needs `rtc.interfaces.includes` with the name of its real one.
- **The relay is coturn.** LiveKit's own stays off, so its `turn.allow_restricted_peer_cidrs` changes
  nothing there. If the server's address is private, `NODE_IP` opens coturn for that one address. A
  LiveKit of your own with its own relay needs that option, with exactly its address and `/32`.

- **Without webhooks** everything still works, but crashes and old tokens are noticed only by the
  sweep, up to 30 seconds later.
- **Without revocation** someone who was put out can come back with their last token. The server
  notices it, moves everyone else to a new room and closes the old one 15 seconds later.
- Several workspaces can share a LiveKit. Rooms are named `<workspace>_<call>_<generation>`, and the
  server never touches others.

## Use it from another feature

Implement [`CallWatch`](watch.rs) and add it to your module with `.watch_calls::<YourWatch>()`. No file
here changes.

| For | Use |
| --- | --- |
| Notifications: ring | `moment` with `Ringing(people)`. Queue the push in that transaction. `RingStopped(people)` takes it away again |
| Notifications: missed calls | `Ended { missed, .. }`. Whoever declined isn't in it |
| Chat: call messages | `Started` and `Ended`. `CallInfo` has the channel, who started it and when. Keep the call's ID as plain text, because the call is deleted after five minutes |
| Meetings: who may enter | `admit`. It is also asked for grants and after every change of access. An error refuses. `Admitted` is needed from at least one watch for a call without a channel. The default is `NoOpinion`, which admits nobody |
| Meetings: whom to ask | `leads` adds to `putOut.ask`, which tells someone who was put out who can let them in again |
| Meetings: waiting alone | `holds_open` keeps a call with one person in it, as for a scheduled call inside its window. By default nothing does |
| Transcripts | `Started`, `Joined`, `Left` and `Ended`. A recorder joins with a token of a kind other than `STANDARD`, and is then left alone |

Your code runs inside the transaction of the change, so an error undoes it. Queue a job for anything
slow. When something that `admit` looks at changes, call `ctx.access_changed`.

**For the report of an import,** [`without_speak(db, now)`](unheard.rs) lists everyone who can enter calls
and can't speak there, by the roles or the override that decide it. It only reads, and it is empty if the
enforced `Speak` changes nothing. Call it once members, roles, overrides and channels are stored.

**For meetings, guests and transcripts** there is more in [`meet.rs`](meet.rs), for this crate only: a call
without a channel, a seat for a guest, their way into LiveKit, and the notice that a call is being
transcribed. `admit_guest` and `hosts` belong to it. A guest is in a call only while a watch admits them.

## Decisions

- **Speaking needs `Speak`.** See [the changes](../../../../docs/rust-redesign/changes-from-1x.md#calls).
- **Muting** takes the microphone away with `UpdateParticipant` until a moderator gives it back. Then it
  is still muted, and only its owner turns it on. It lasts for the call, also if the person leaves and
  comes back.
- **Whoever was put out of a call has no power in it,** also as a moderator or host. Letting somebody in again needs no
  rank, so they would let themselves in. The bots that they hold go out with them, see [bots](../bots/README.md).
- **Conversations have no moderators.** Neither muting nor removing works there.
- **Narrower rights** reach a running connection within about a second, and its sound isn't cut. Only
  `RemoveParticipant` takes a time for the revocation, and it also disconnects. `UpdateParticipant` refuses
  tokens that are older than a minute, so the server repeats it after 62 seconds. By then every token from
  before the change is refused. Within that minute an old one can bring the old rights back until the next
  look, which a webhook starts at once. Putting someone out has no such gap.
- **Repeating a token request is safe,** because `calls.grant` is a query. The server keeps the answers of
  commands for a month, so a token must never be in one.

## Tests

[`tests/calls`](../../tests/calls/main.rs) plays LiveKit with the rules of version 1.14.1 for tokens and
revocations. The job `calls` in CI runs [`live.rs`](../../tests/calls/live.rs) against the real one, and
[the one of meetings](../../tests/meetings/live.rs) after it.
