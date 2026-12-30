# Calls, for every client

The rules of being in a call: [`Session`](src/lib.rs) is told what the person did, what the server said and how
the connection to LiveKit is, and answers with what to do. It has no network, no clock and no renderer.

- **The server decides who is in a call.** LiveKit only says how a connection is. If LiveKit ends one that the
  server still has a seat for, it is tried again a few times.
- **Only people of the newest [`Call`](../api/src/calls.rs) are heard.** `Allow` has their identities.
- **An answer that comes too late** gives its seat back, and names it, so that it can't touch a newer one.
- **When the call moves to another room,** the old connection ends first, and at once. It can move only to leave
  somebody behind whom LiveKit doesn't put out, and nothing more may reach them. The list of calls can say it
  first, or a grant: both lead through the same operation. A grant for an older room isn't used.
- **A share** has a name, and is no part of what is said about microphone and camera. The server keeps the name in
  our row. Once it has ours, any other `sharer` ends it, also nobody. Saying the same one again takes the screen
  from nobody.
- **One report after the other.** The server can put a command off and take the next one first. So the end of a share
  waits for the answer to its start, and is said a few more times if it gets none itself. For what replaces itself, such
  as the microphone and the camera, [`newest`](src/newest.rs) keeps one on its way and then sends the newest.
- **Muted stays muted** until the person unmutes. Whoever may not speak is muted, and a right that comes back opens
  no microphone.
- **A guest's visit** is in [`guest`](src/guest.rs): the link, the name, each way in which it can end with its words,
  and what a guest sees of a call as a `Call`. The `Session` then does the rest, as for everybody else.
- **A voice on its way into a transcript** is in [`scribe`](src/scribe.rs): when a client may send what the person
  says, when it needs a connection, and when it comes back. It says what to do, and whoever runs it does it. The
  desktop has the same [rules](../media/README.md#the-voice-for-the-transcript) in its engine.
- **Reading transcripts** is in [`transcript`](src/transcript.rs): the list, the lines of one as turns, and what can be
  done about a summary.
- **Devices** are chosen in [`devices`](src/devices.rs): what a browser keeps, and what of it
  needs the microphone to be opened again.
- **A poor connection** makes a camera smaller and then turns it off, by the rule in [`network`](src/network.rs).
- **Moderators and hosts** find what they may do about whom in [`moderate`](src/moderate.rs).
- **Whoever invites guests** finds the rest in [`invite`](src/invite.rs): the code and address of a link, how long it
  can last, whether it still works or is paused, and who waits to be let in.
- **A small window** with room for one shows whom [`focus`](src/focus.rs) names.
- **The stage** in [`stage`](src/stage.rs) keeps everyone in the order in which they came, with a share or whatever
  somebody chose in front. It never sorts by who speaks, and nothing moves while the pointer is over it.
- **A server without calls** says so, and [`service`](src/service.rs) has the words: that they aren't set up, or were
  switched off. The button for calls stays there, quiet, and says so when it is pressed. Only the page of a call
  says it by itself. A running call that the server stops then is `Stopped`, not `Ended`.
  Follow the stream `calls` from a new snapshot after each reconnect: a server that was set up in the meantime has no
  event about it.
- **Two answers are read by hand** in [`answer`](src/answer.rs), because serde's code for them is large and the web
  client has to load it.
- **Sound is held back for three seconds** for someone who enters a call that is being transcribed. When a transcript
  begins in the middle of a call, the call goes on: the server's rule is about the sound for the transcriber, which
  always has to wait until its notice was on screen for that long. Only a notice that can be read counts, and
  without a break: all of it is in sight, and its page or window is in front. Whoever runs the rules says so with
  `sees`.
- **Calls that are over** are forgotten after five minutes, except the one that a notice is about.
- **Asked before anything is taken:** the seat from another device, the way out of the present call, or the seats of
  people who aren't invited to a meeting.
- **A planned meeting** is joined with `join(Target::Meeting { .. })`. Its answers go to `entered_meeting`. What one can
  do at its door, and the words for that, are in `client-connections`.

## Who can hear you

**The others** hear you if all of the first five are so. **The transcriber** gets your voice if all eight are.
Each condition is checked again whenever anything changes.
An unmute is always a person's own doing: nothing that comes back, be it a right, a line or a room, unmutes.

| | Condition | Web, members | Web, guests | Desktop | Phones |
| --- | --- | --- | --- | --- | --- |
| 1 | You may speak, and no moderator has muted you. Whoever may not is muted, and stays so when they may again | [S](src/tests.rs) `a_right_to_speak_that_comes_back_opens_no_microphone`, `whoever_was_silenced_…`. [D](../../web/tests/demo-calls.spec.mjs) "a right to speak that comes back opens no microphone" | S. [G](../../web/tests/harness-guest.spec.mjs) "a guest who may speak again is still muted" | [E](../media/src/engine/tests.rs) `a_moderator_takes_the_microphone_and_gives_it_back` | E |
| 2 | You are neither muted nor deafened | D "mute and deafen reach the engine and the others" | G "in the call a guest sees who is there and leaves" | E `push_to_talk_and_mute_gate_what_is_sent` | E. [P](../screens/src/tests/chat/camera.rs) `a_late_answer_about_the_microphone_…` |
| 3 | With push-to-talk, you hold the key or button in this call | D "with push-to-talk one is heard only …", "nothing is held for longer than it can be …" | There is none | E `a_key_that_stays_down_is_not_down_in_the_next_call` | P `whoever_holds_the_button_…`, `the_button_is_let_go_…` |
| 4 | You came in before the transcript began, or its notice has stood in sight for three seconds | S `no_sound_leaves_before_the_notice_…`. D "whoever enters a call that is being transcribed …", "a notice that nobody can see doesn't count" | S. G "the notice of a transcript has to be seen …", "… stays in sight, or doesn't count" | E `nobody_is_heard_before_the_notice_has_stood`. [W](../../apps/desktop/src/calls/tests.rs) `a_notice_behind_another_app_does_not_count` | E `a_phone_is_silent_until_the_notice_…`. P `a_notice_behind_another_app_does_not_count` |
| 5 | Your line leads to the room that the call has now | S `nothing_more_goes_into_an_old_room_…`, `the_grant_can_be_for_a_newer_room_…`. D "the old room is left …", "a grant for a new room …" | S | E `a_call_that_moves_leaves_nothing_…`. [N](../media/src/session/tests.rs) `a_new_room_generation_moves_the_connection` | E, N |
| 6 | The server has taken your microphone, and the line that sends it works | [T](../../web/tests/call/trial.mjs) "join and leave", "the right to speak, taken and given" | T | E `nothing_is_written_down_that_the_call_does_not_hear` | E |
| 7 | The notice of this transcript has stood in sight for three seconds, whenever you came | [V](src/scribe.rs) `only_a_notice_that_is_seen_without_a_break_counts`. D "a voice goes to the transcriber once …" | V, G as in 4 | E `the_transcriber_hears_us_after_the_notice_…`. W as in 4 | E |
| 8 | You don't keep your voice out. The server drops it too | V `keeping_out_closes_first_…`. D "keeping one's voice out ends the stream …" | V. G "a transcript is announced, and a voice can stay out of it" | E `staying_out_counts_at_once_…` | E |

S, V and N are tests of rules alone. E has a made-up room, and T a real LiveKit in three browsers. Guests have the
same rules (S, V) and the same engine (T) as members, and the page only hands them on. The server's part of 1
is in [`access.rs`](../../backend/tests/calls/access.rs) and [`moderation.rs`](../../backend/tests/calls/moderation.rs),
of 5 in [`rooms.rs`](../../backend/tests/calls/rooms.rs), and of 8 in
[`ingest.rs`](../../backend/tests/meetings/ingest.rs).

The web client uses it in [`features/calls`](../../web/features/calls/src/lib.rs). The desktop's engine has its own
copy from before the server was written, and is to move here.
