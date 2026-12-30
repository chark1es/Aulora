# Meetings, guests and transcripts

What is planned about a call, who may come without an account, and what is written down. The call itself,
with its seats, rooms and LiveKit, stays in [`calls`](../calls/README.md).

## Meetings

- **A meeting is in a channel or has a room of its own.** The room is a call without a channel. Only
  [`gate`](gate.rs) can admit someone to it, and it does so for people on the list, administrators, and
  those whom a host has let in.
- **The first one who joins starts the call,** or claims the one that the channel already has. A call never
  belongs to two meetings.
- **Nobody is put out without a question.** If people who aren't invited are in that call, joining answers
  `inUse` with their number, and changes nothing. The same command with the `claim` from that answer puts
  them out, and only them: if somebody else has come since, it asks again. Neither a job nor letting a guest
  in ever takes a busy room over. Whoever had to go sees `putOut` in the call, or `displaced` as a guest.
- **Time.** A meeting opens some minutes before its start and ends after its duration, or after four hours.
  A job does both, and a sweep each minute finds what a lost job left. Until the end, a host can wait
  alone in the call.
- **The door.** Before a meeting opens, invited people can wait. Whoever isn't invited knocks. Hosts answer
  both. An admission lasts for the whole meeting, so that people can come back, and moves with its end.
  `meetings.lock` closes the door for newcomers.
- **Hosts** planned the meeting and may still plan some, or hold `ManageScheduledCalls`. While it runs they
  can end its call, and silence and remove people in it. Not administrators, and nobody whose highest role is
  above their own. Someone with an equal role isn't above, or most hosts couldn't act at all. In any other
  call they have no more rights than before.

- **A change that waited undoes no later one.** `meetings.update` has what the person saw of each thing that they change:
  texts, lists, the start, the length and how early people can join. If somebody else has made another one of it since,
  the server refuses. In the forms a day and a time are one start, so two hosts who each change one of them never make a
  third start of it (`Form::follow` in `aulora-client-connections`).
- **A meeting can have one note.** `meetings.note` makes it or returns the one there is. It is an ordinary
  [note](../notes/README.md) with the meeting's title: whoever may see notes can read it, also without seeing the
  meeting. Clients say so before the first one is made. `Meeting.note` is only there for people who may see notes.

Clients follow the stream `meetings`. Each account gets what it may see, and hosts also get who waits.

## Guests

A member makes a link. The guest gives a name, waits in the lobby, and is let in by someone who answers for
the call: whoever made one of its links and is in it, or holds `ManageGuestAccess`. Either way they have to be able
to join that call themselves.

- **Nobody comes back as their own guest.** Whoever can't join a call, such as the owner of the workspace in a private
  channel that they aren't in, sees none of its guests, lets nobody in and doesn't get the list of its links. Whoever
  sees a meeting that they can't join gets only the links that they made themselves. Somebody in the call who may let
  guests in still can, also in an invite-only meeting and in a room of its own.
- **A link lets people in only while whoever made it may join there.** That is asked at each knock and again when
  somebody lets the guest in. So it holds for every way of losing a place, also a timeout, and the link works again once
  they are back. Until then members see it as `paused`. When the membership ends, the link ends for good.
- **A lobby goes from the screen with the right to see it.** Everybody on the stream `meetings` gets the event `lobby`,
  without content if they don't answer for that call. `guests::tell_again` sends it when rights, the list of a meeting
  or who is in the call change.
- **Every link can be ended** by whoever holds `ManageGuestAccess`, also one to a place that they don't see. The log
  names each link that somebody made.
- **Guests who are in stay** when their link ends or pauses. Everybody in the call sees them, and whoever answers for them
  can put them out.
- **A guest goes with whoever let them in,** if that person loses their place: the channel, the right to join, the
  meeting, the membership, or because a moderator put them out of the call. A timeout counts too, also a short one,
  because it ends that person's own seat. Whom somebody else let in stays, because someone who may be there has vouched
  for them. It doesn't matter who made the link, or whether that person was in the call, and leaving a call loses
  nothing. `guests::put_out_with` does it in the same transaction, and the log has `guestCall.remove` with
  `because: hostLostPlace`. The guest reads that they were taken out of the call, and can knock again if their link
  still works.
- **The lobby says who made the link** that a guest came with. Whoever lets them in vouches for them, and so knows whom
  to ask.
- **A bot answers for no guest.** It gets neither `CreateGuestLinks` nor `ManageGuestAccess`.
- **A meeting has its own guests.** Once an invite-only meeting has the call of a channel, a link to the channel
  leads nowhere, and nobody lets its guests in. While the door of a meeting is closed, only its hosts let guests in.
- **The client makes the code and the token,** and the server stores only hashes. A lost answer can
  therefore be asked for again, and no answer that the server keeps has a secret in it.
- **Guests have routes of their own** in [`page.rs`](guests/page.rs), and no commands, queries or streams.
  Each request reads their token again. `watch` waits up to 25 seconds for news, and looks again only
  after a change of its own call or meeting: `ctx.guests_look` says so.
- **They see one call.** No account ID, channel name or ID of the call is in what they get. Everyone's
  LiveKit identity is random.
- **One answer for every link that can't be used,** whatever the reason.

| Limit | |
| --- | --- |
| Links that work | 20 for a call, 5 of them by one member. Used up, expired and revoked ones don't count |
| A link | 1 hour by default, 7 days at most, 5 uses by default, 25 at most |
| Knocks | 10 a minute for a link, 60 a minute from one address |
| In the lobby | 10 for a link, for 10 minutes each |
| In a call | 8 guests, for 4 hours each |
| Waiting for news | 3 requests of one guest. One more ends the oldest |
| At the database at once | 2 requests of one guest, 3 of one network, 6 of all guests, on each server |

## Transcripts

- **The server never gets the sound.** Each client sends its own microphone to the transcriber, with a
  ticket for that one voice. The transcriber sends text back.
- **Everyone in the call is told.** `Call.transcript` is set for as long as it runs, and clients show a notice
  all that time. They send the transcriber nothing before it has stood for three seconds
  ([`NOTICE_MS`](../../../crates/api/src/transcripts.rs)). If a transcript starts in the middle of a call, the
  call's own sound goes on. Whoever joins a call that is being transcribed already is heard only after these
  three seconds.
- **Keeping your voice out** holds on the server too: no more tickets, and what is said from then on is dropped.
  If they let it in again, what they said in between stays out, however late it arrives.
- **Last words** count for 30 seconds after a stop, or after someone has left, if they were said before.
  Someone whom a moderator put out has no such time.
- **Whoever may read transcripts reads all of them,** as in 1.x, whatever channel the call was in.
- **What is said is sealed.** A search therefore opens the lines and reads them, up to 2,000 for each
  answer. The client goes on with the cursor.
- **Summaries** go to the service that an operator set up in the app. It has to be public, also after its name
  was looked up, or in `SUMMARY_ALLOWED_HOSTS`. Where clouds keep their credentials is out of reach in every
  case, and redirects aren't followed. Before each request the server checks again
  that the addon is on, the transcript is there and the key is still set.
- **A new summary takes a correction away only if that was seen.** `transcripts.summarize` says when the summary had
  been corrected last as the person saw it. If somebody has corrected it since, the server refuses. While a new one is
  being written, nobody can correct the old one.

### The program that listens

[`runtime.rs`](transcripts/runtime.rs) is the only file that talks to it. It has to:

1. take the ticket on `/transcribe/ws` and check it with the shared secret,
2. post lines to `/transcription/ingest`, with a number that goes up for each voice,
3. say every minute on `/transcription/hello` whether a model is loaded, and
4. download a model when it is asked on `/admin/model`, and report on `/transcription/model`.

The requests are those of 1.x, so its container works with only its three addresses changed. Which
program 2.0 ships is question Q1 for the owner:

| Answer | What changes here | What else it means |
| --- | --- | --- |
| Keep the Python service with Parakeet | Nothing | A Python image stays in the product |
| A Rust service with ONNX Runtime | Nothing | The same model and size. Port the pauses and frames. ONNX Runtime is C++ |
| A Rust service without C++ | `MODELS`, if another model is needed | Slower on a CPU. Has to be measured first |
| `whisper.cpp` | `MODELS` | More languages. Words of silence have to be filtered |
| A service outside | `runtime.rs`, and a setting for its key | Sound leaves the server, so people have to be told |
| None | The addon can't be switched on | Old transcripts stay readable |

### What an operator sets

| Variable | |
| --- | --- |
| `TRANSCRIBER_TOKEN` | The shared secret. Without it there are no transcripts |
| `TRANSCRIBER_URL` | `http://transcriber:8787` by default |
| `SUMMARY_ALLOWED_HOSTS` | Hosts in the own network that may write summaries, as `host` or `host:port`, separated by commas. Without a port only 80 and 443. They may use http |

The transcriber needs `CONVEX_INGEST_URL`, `CONVEX_MODEL_STATUS_URL` and `CONVEX_HELLO_URL`, which point to
the three `/transcription/` paths of this server. The proxy passes `/transcribe/` to the transcriber, and
must not pass `/transcription/` to this server from outside.

## Use it from another feature

Implement [`MeetingWatch`](watch.rs) and add it to your module with `.watch_meetings::<YourWatch>()`. No
file here changes.

| For | Use |
| --- | --- |
| Notifications | Done, in [`notifications/meetings.rs`](../notifications/meetings.rs). `Opened { people }` is the reminder, once for each meeting |
| Calendar | `copy` puts a meeting into someone's own calendar or changes it, and `drop_copy` takes it out |

Everything runs in the transaction of the change. An error undoes it, so queue a job for anything slow.
`MeetingInfo` has no title, because titles are content.

**For a checkup,** `transcriber_health(state)` asks the transcriber how it is. `Silent` means that it answers
but never reports here, which is usually another `TRANSCRIBER_TOKEN` or a wrong address on its side.

**Copies in calendars** are written by [`calendar/meetings.rs`](../calendar/meetings.rs). `meeting_copies` says who
wants one, and the calendar keeps what is really there:

| What happens | The copy |
| --- | --- |
| The meeting changes or is cancelled | Changes, or goes |
| Someone can't see the meeting any more | Goes from their calendar |
| They delete it at Google | Stays away until they ask again. `copies_ended` tells the meeting |
| Google takes the grant away | Waits, and gets the newest text once they connect again |
| They disconnect their calendar | Stays there as it is. Nothing changes it any more |
| Someone leaves the workspace | Stays as it is, because Aulora may not use their account any more |

## Locks

Policy, then a guest link, then a meeting, then a call, then guests, transcripts and speakers. What a call
tells the others arrives with the call locked, so [`gate`](gate.rs) only reads meetings, and nothing behind it
locks a call.

## Tests

[`tests/meetings`](../../tests/meetings/main.rs) plays LiveKit, the transcriber, the summary service and a
calendar. [`live.rs`](../../tests/meetings/live.rs) has a room without a channel, a guest, and a room that a
meeting takes over, against the real LiveKit. [`tests/import/meetings.rs`](../../tests/import/meetings.rs) moves meetings, links and transcripts
over from 1.x.
