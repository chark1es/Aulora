# Calls

Who is in a call, who is being rung, and the way into its LiveKit room. All media goes through
[LiveKit](livekit.rs). Without it there are no calls, and the server doesn't announce `calls`.

## How it works

- **One call for each channel.** Voice channels and conversations have calls. A unique index makes
  two people who start one at the same moment meet in the same call.
- **One seat for each person,** on one device and one sign-in. Every entry gets a higher
  generation, and requests name the generation that they speak for. The LiveKit identity is
  `<user>#<generation>`. A late request or an old token therefore never affects a newer seat.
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
| Someone alone is disconnected | after 5 minutes, or `AULORA_CALL_ALONE_TIMEOUT_SECONDS` |
| A seat that LiveKit doesn't have is freed | after 75 seconds, at the next sweep |
| A call ends because LiveKit doesn't answer | after 5 minutes |
| A token works | for 10 minutes. LiveKit accepts it for one minute longer |
| An ended call is forgotten | after 5 minutes |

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
| Meetings: who may enter | `admit`. It can only refuse more. It is also asked for grants and after every change of access |
| Meetings: waiting alone | `holds_open` keeps a call with one person in it, as for a scheduled call inside its window |
| Transcripts | `Started`, `Joined`, `Left` and `Ended`. A recorder joins with a token of a kind other than `STANDARD`, and is then left alone |

Your code runs inside the transaction of the change, so an error undoes it. Queue a job for anything
slow. When something that `admit` looks at changes, call `ctx.access_changed`.

**Left for meetings.** These parts are prepared, and nothing uses them yet:

- `calls.channel_id` can be null, for a meeting with a room of its own. Such a call needs `Connect` in
  the workspace and every `admit`. Without any watch nobody can see it. The code that creates one is
  missing.
- `call_seats` has no foreign key to accounts, and `session_id` can be null, so a guest's session ID can
  hold a seat. A name for guests in `Participant`, their own way to a grant, and `rights` for someone
  without an account are missing.

## Decisions

- **Speaking needs `Speak`.** See [the changes](../../../../docs/rust-redesign/changes-from-1x.md#calls).
- **Muting** takes the microphone away with `UpdateParticipant` until a moderator gives it back. Then it
  is still muted, and only its owner turns it on. It lasts for the call, also if the person leaves and
  comes back.
- **Conversations have no moderators.** Neither muting nor removing works there.
- **Narrower rights** reach a running connection within about a second. A token from the last minute can
  still bring the old rights back for a moment, because LiveKit refuses only older ones after
  `UpdateParticipant`. The next look corrects it. Putting someone out has no such gap.
- **Repeating a token request is safe,** because `calls.grant` is a query. The server keeps the answers of
  commands for a month, so a token must never be in one.

## Tests

[`tests/calls`](../../tests/calls/main.rs) plays LiveKit with the rules of version 1.14.1 for tokens and
revocations. The job `calls` in CI runs [`live.rs`](../../tests/calls/live.rs) against the real one.
