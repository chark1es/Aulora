# Calls, for every client

The rules of being in a call: [`Session`](src/lib.rs) is told what the person did, what the server said and how
the connection to LiveKit is, and answers with what to do. It has no network, no clock and no renderer.

- **The server decides who is in a call.** LiveKit only says how a connection is. If LiveKit ends one that the
  server still has a seat for, it is tried again a few times.
- **Only people of the newest [`Call`](../api/src/calls.rs) are heard.** `Allow` has their identities.
- **An answer that comes too late** gives its seat back, and names it, so that it can't touch a newer one.
- **When the call moves to another room,** the old connection ends first, and at once. It can move only to leave
  somebody behind whom LiveKit doesn't put out, and nothing more may reach them. A grant for an older room
  isn't used.
- **A share** is claimed once, and never again with anything else that is said. The server counts the claims of a
  seat in `shares`. Once it has counted ours, any other `sharer` ends it.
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
  can last, whether it still works, and who waits to be let in.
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
  always has to wait until its notice was on screen for that long. Only a notice that is drawn, on a screen that
  shows it, counts, and without a break. Whoever runs the rules says so with `sees`.
- **Calls that are over** are forgotten after five minutes, except the one that a notice is about.
- **Asked before anything is taken:** the seat from another device, the way out of the present call, or the seats of
  people who aren't invited to a meeting.
- **A planned meeting** is joined with `join(Target::Meeting { .. })`. Its answers go to `entered_meeting`. What one can
  do at its door, and the words for that, are in `client-connections`.

The web client uses it in [`features/calls`](../../web/features/calls/src/lib.rs). The desktop's engine has its own
copy from before the server was written, and is to move here.
