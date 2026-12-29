# Calls and meetings on the web: plan

Written 28 December 2026, against `rust/web-chat` (`cfbe6ef5`) and the server on `rust/meetings-calendar`. Of the
code, only the trial of the engine exists. Where this disagrees with [the architecture](architecture.md), the architecture wins.

## Which LiveKit client

| | Brotli | What it means |
| --- | --- | --- |
| `livekit-client` 2.23.0, JavaScript, Apache-2.0 | 127 kB, measured on its minified file | Complete and tested. Alone it is twice the guest page's limit. [D5](architecture.md) doesn't list it as an approved dependency |
| LiveKit's Rust SDK | — | Links the native WebRTC library and has no build for browsers |
| **A small client of our own, in Rust** | 63 kB alone, about 35 kB as a part of the client, which has an allocator already | The browser does media, codecs, echo and congestion. What remains is one WebSocket, the peer connections, and coming back after a loss |

**Decided: our own. It has passed the trial that could have failed it.** It needs about 15 of LiveKit's message kinds: no
data channels and no regions. 1.x encrypts media only as WebRTC always does, so there is nothing more to carry
over. It sends cameras in VP8, and shared screens in VP9 from Chromium where everyone can show it. It shows AV1 from
others where the browser can. The deployment pins LiveKit 1.14.1, so the protocol changes only when we change it. The risk is in
reconnects and in differences between browsers.

The trial is [its own workflow](../../.github/workflows/rust-web-call.yml) with
[these scenarios](../../rust/web/tests/call/trial.mjs), each done three times against the real LiveKit, in
Chromium, Firefox and Safari itself, and between two of them. All 23 passed three times in
[run 52256459007](https://github.com/chark1es/Aulora/actions/runs/52256459007), and a shared screen had its whole
size after a second at most. Real devices and networks, and the pickers of Firefox and Safari, have to be tried by
hand. Should something basic fail there, `livekit-client` can still take its place behind
[the same interface](../../rust/web/crates/call/src/call.rs), and the pages don't change.

## What is downloaded, and when

The last measured build (run 52227740094) has 800 kB for the signed-in client, with a limit of 400, and 43 of
60 kB for the guest page, which has no lobby yet. So nothing here may join the first download except what
rings and the call bar.

| Part | When | Limit, Brotli |
| --- | --- | --- |
| Ringing, Join, the call bar | Right after the first screen, if the server has calls | 60 kB |
| **The call engine** | The first Join. For a guest, while they wait in the lobby | 60 kB |
| Stage, device settings | With the engine | 60 kB |
| Meetings and transcripts | When first opened | 60 kB |
| Guest page with the lobby | At once | 60 kB, as today |

- Both are parts of the client, cut out in `apps/web/src/parts.rs` like the settings, so they share its allocator
  and decoders. The engine only knows an interface, so a page in JavaScript can use it too, as the trial does.
- The guest page is another program and gets the engine as a part of its own.
- The service worker keeps every part of the client, so a page that was open before finds the engine without
  asking the server.
- If a part can't be loaded, the page says so and offers to try again. Nobody has a seat before the engine runs.
- The guest page has 16.6 kB left. If the lobby doesn't fit, it stops using the client's address parser: in
  the signed-in client, `url` and `idna` weigh 16 kB.

## Crates

| Crate | What |
| --- | --- |
| `crates/client-calls` | The rules that every client shares, without network or clock: joining, takeover, new grants, moving rooms, reports, notices. It starts from `session.rs` of the desktop engine, which was written before the server was. Heartbeats go, identities are opaque, and `inUse`, `putOut` and `report` are new |
| `web/crates/call` | The engine: signalling, peer connections, devices, levels |
| `web/features/calls` | Ringing, call bar, stage, device settings |
| `web/features/meetings` | Meetings and transcripts |
| `web/apps/guest` | The guest page, with the stage but without Leptos |

The routes exist: `/calls/<id>`, `/meetings`, `/meetings/<id>` and `/transcripts/<id>`. After a restart, a call
never opens by itself. The page offers to go back.

## Screens

**1. Joining.** A voice channel shows who is in it. Join asks for the microphone, and says how to allow it if
the browser refuses. One can join without one, to listen. The answers `elsewhere`, `full`, `off`, `ended` and
`inUse` each have their own text. `elsewhere` and `inUse` ask first.

**2. Ringing.** A card over every view, with a sound, a focus that doesn't jump, Answer and Decline. Whoever joins
calls with their camera on also has Answer without camera, for this one call. Push wakes a closed page.

**3. Call bar.** Above all views, for as long as the call lasts: where, how long, who speaks, mute, deafen,
camera, share, leave, and back to the stage. It also has the countdown for someone alone, with Stay, and the
mark that the call is being transcribed. The call belongs to the page and not to a view, so moving through the
app never ends it.

**4. Stage.** Tiles, one shared screen large, names, guests with a badge, muted and connection marks. Whoever
may, finds silence, remove, let in again, and End in a person's menu.

**5. Who is speaking.** LiveKit says it for everyone, which works for people who aren't in view too. One's own
level comes from the microphone, so a muted person who talks is told. It is a ring and a mark, and a screen
reader finds it in the person's name. It isn't announced.

**6. Devices,** in the settings and on the stage: microphone with a level, camera with a preview, speakers where
the browser lets a page choose them. If a device goes, the default takes over and a notice says so.

**7. Sharing.** The browser's own picker. The button is missing where the browser can't share, as on phones.
Sound is offered only where the browser gives it. One person shares at a time, and the server decides. Whoever is
replaced stops sending as soon as they hear of it, also if no state of the call ever showed them as the one
who shares.

**8. Guest page.** Name and company, device check, the lobby with its state, then the stage. It polls with
`watch`, and shows only what `GuestRoom` has. It says `denied`, `removed`, `displaced`, `left` and `expired` in
words that name nobody.

**9. Meetings.** Next and past, plan, change, cancel, invite people and roles, the door with who waits, guest
links that are shown once, the calendar copy, and the lock. Times are in the reader's zone, with its name.

**10. Transcripts.** The live text in the call, the list, one transcript with summary, corrections, search in
parts, export, and the operator's settings. Each client sends its own microphone to the transcriber, once
the notice has been on screen for 3 seconds, and only if the person doesn't keep their voice out. The call
itself goes on. Whoever enters a call that is being transcribed is heard only after those 3 seconds. They count
from when all of the notice is in sight, in a page that is in front, and begin anew if it is scrolled away, covered or
behind another page. For guests it stays at the top of the window. The transcriber gets a voice only while the call
has it, too: all conditions are in [one table](../../rust/crates/client-calls/README.md#who-can-hear-you).

## Rules for all of them

- **Play only identities that are in the newest `Call`.** Everything else stays silent.
- **A new grant for every connection.** The token that LiveKit offers for reconnecting isn't used, so that the
  server decides each time. The proxy's log leaves out the query, which has the token.
- **When `room` grows,** leave the old room at once, and then connect to the new one. The call can move only to
  leave somebody behind whom LiveKit doesn't put out, so nothing may be sent there any more, not even for the
  second that the new connection takes. Everyone reads "Reconnecting…" meanwhile. Microphone and camera go on
  by themselves in the new room. A share ends, and says why, because a browser gives a screen only after a click.
  A grant for an older room isn't used, and one for a newer room moves the call just as the list does, before
  anything else is asked for.
- **While `report` is set,** send `calls.report` each minute, but only with a connection that really works.
- **One client ID for each tab,** held by a Web Lock. A duplicated tab gets a new one, or it would take the
  seat without a question.
- **Leaving the page** sends the leave with `keepalive`. The unload warning appears only for unsaved text.
- **An update of the client** waits until the call is over.
- **Only what is seen is received.** A tile asks for the size that it has, and a hidden page gets no video.
- **Tracks stop as soon as they aren't used,** so that the browser's recording mark tells the truth.
- **A guest's token stays until the tab closes,** in `sessionStorage` with the browser's ID, so that a reload in the
  middle of a call doesn't mean knocking again. Leaving, being removed and being refused delete both.
- Diagnostics get no names, tokens or addresses.

## Order of work

1. **Trial of the engine,** as above. Done, and passed. Its limit is 64 kB alone.
2. **Shared rules** in `client-calls`, with the desktop engine moved onto them.
3. **Joining, ringing, call bar, devices.** Voice only. Waits for the split of the client.
4. **Guest page.** Early, because its limit is the tightest.
5. **Stage, cameras, sharing, moderation.**
6. **Meetings:** list, planning, the door, guest links.
7. **Transcripts:** notice, opt-out and live text first, then the library and the settings.

Each step is one PR with tests for refusal, retry, two tabs, a restart, a takeover and access lost in the middle.

**Tests.** The [stage](../../rust/web/tests/real/stage.mjs) gets a LiveKit container, as the job `calls` has. Chromium
and Firefox have devices that aren't real, and a test reads from the receiver whether sound and pictures arrive.
Playwright's WebKit isn't Safari, so the trial drives Safari on a Mac through WebDriver.

**Only real devices show:** Safari on a Mac and an iPhone, Bluetooth, a phone call that interrupts, echo between
two machines in one room, battery, and a strict company network.

## Missing outside the client

- **The proxy** on `rust/server-packages` sends `/call/guest` to the signed-in client, and has no way to
  `/transcribe/`. Guests and transcripts can't work until `site.conf` has both.
- **Codecs,** done. Each client says what it can show when it enters, and every `Call` has the common list. A client
  that says nothing, as 1.x does, counts as VP8 alone. A share from Chromium goes out in VP9 while everyone can show that, and
  moves to VP8 when somebody comes who can't. It stays there until it ends. Phones can't: LiveKit builds their
  engine without VP9. Firefox and Safari share in VP8, because small text got blurrier in Firefox's VP9, and
  Safari wasn't measured. Cameras stay in VP8, which has several
  sizes in every browser.
- **`budget.mjs`** has to know the new parts. Now it counts every Wasm file that doesn't begin with `guest` as
  the first download.

## Features of 1.x that come after the first call

Nothing of 1.x is left out for lack of time. The rows are those of the [feature audit](feature-audit.md). The size
is the work: S is days, M about a week, L more. "Order" is within this table, and each is loaded when it is first
turned on.

| Order | Row | What | Needs | Size | Waits for a decision |
| --- | --- | --- | --- | --- | --- |
| With step 3 | V10 | Choice of devices and resolution, echo cancellation, automatic gain, mirroring, join defaults | The browser's own constraints, and `Call.speaker` where a browser has it | M | No |
| With step 5 | V08 | Resolution, rate and sound of a share | The engine has it | S | No |
| 1 | V14 | Camera down and then off on a bad network, with undo | `getStats` every 3 seconds, in the engine | S | No |
| 2 | V10 | Input gain, levels, noise gate, push-to-talk | An audio worklet of our own | M | No |
| 3 | V15 | Picture in picture: a document where the browser has it, else a drawn video. Off, and closed at once, without `Workspace::pip_video_enabled` | A second window with the stage's styles, and a canvas for Safari and Firefox | M | No |
| 4 | V11 | Enhanced noise suppression, RNNoise in 1.x | The worklet of 2, and a small network in plain Rust, about 100 kB. Its crate and weights go into the license inventory | M | **No runtime,** but it has learned weights. I read Q1 as allowing it. Please confirm |
| 5 | V13 | Built-in and own backgrounds, blur: the drawing, the settings, the pictures | A thread beside the page with WebGL, tried with a drawn person before a green wall | M | No |
| 6 | V13 | Finding the person in the picture | The model of 1.x, 250 kB, worked out by plain Rust in `rust/crates/person` | L | **No runtime,** decided on 28 December 2026 |

Voice isolation (V12) isn't in 2.0.

**V10 is built** (28 December 2026). What differs from the table, and from 1.x:

- The choices are in the browser, under `aulora.devices`. Those of 1.x aren't taken over.
- The filter for level and gate is 50 lines of plain JavaScript beside the page, in the file that reads a voice for
  the transcript. For arithmetic this small, a Wasm of its own would only cost time to load. The network of V11
  needs one.
- Only somebody who changes the level or the gate has a filter. In 1.x everybody had one, with a gate far below any
  voice.
- If a browser can't run the filter, the microphone is sent as it is, and the dialog says so.
- A device that isn't connected gives way to the system's own, and the dialog shows that.
- The space bar talks only where it means nothing else. In 1.x it also took it from buttons, so nobody could press
  one with it. There is a button to hold as well, for phones and for whoever can't hold a key.
- **Still missing:** making the others louder than they are. 1.x went to 200 %, by playing them through Web Audio.
  Here a browser's own player plays them, and it ends at 100 %.

**V13 is written** (28 December 2026). What differs from 1.x:

- **The camera's own picture never leaves the page.** What covers it hands out finished pictures only. Until the person
  is found for the first time, all of a picture is covered; 1.x showed the room for that moment.
- **If it can't run, or can't keep up, the camera goes off,** and its owner reads why. They can turn it on again and
  show their room, which is their choice from then on. 1.x sent the plain camera when it couldn't start.
- **It isn't on the page's own thread.** Chromium gives it a stream of pictures, which goes on while the page is
  hidden. Safari has one since version 18, but only in the thread, so the camera's track goes there and the finished
  one comes back. In Firefox, and in an older Safari, the page takes a picture 30 times a second, and a browser may
  slow that down while nobody sees the page. A picture can get lost on that way: after 3 seconds without any, the
  camera goes off and its owner reads why.
- **The choices and the own picture** of 1.x aren't taken over. Whoever hid their room there chooses it again.
- **Guests choose one before they ask to join,** beside their own picture: a blur or one of the four. Theirs isn't kept,
  like everything else of a guest, and there is no own picture for the same reason. A camera whose room can't be
  covered goes off there too.

**The camera is off when somebody joins,** in every call, until they turn it on or have chosen "Join with my camera on",
which is off at first and is kept in this browser. A guest chooses it for one visit. "Sound and camera" has "Show me my
picture" beside the background: nothing of that leaves the page. The first time that somebody shows their room, one
line says that it can be covered.

**What the client says about camera and microphone is what is sent.** Each device has one newest wish. An answer to an
older one says nothing, and one that fails turns off what was there before. What is chosen while a camera opens holds
for it too, and another press of "Camera" takes it back. The engine has the last word: `Mine::On`, `Lost` and `Refused`
change what the client shows. Whoever was muted in a call and loads the page again comes back muted. A guest always
does, without their camera, and with the background that they had chosen.

**V08 is built.** The sizes and rates are those of 1.x, under its names. It begins with 15 pictures a second and not
with 60, because the numbers of the trial are for text. Above 15, movement counts for more than sharp letters.

**V14 is built.** LiveKit tells each client how good its own connection is, so the engine asks for no numbers of its
own. After 9 seconds without a pause the largest picture is left out, and after 9 more the camera goes off. Undo
holds for the rest of the call, as in 1.x, and so does turning the camera on again by hand.

**The text during a call** (H08) stands beside the stage for whoever may read transcripts, and above it on narrow
pages. It follows the end until somebody scrolls back. When the transcript ends, or its reader leaves the call,
the page offers it to them. In 1.x that offer went away after 15 seconds. Here it stays until it is read or dismissed.

**V15 is built.** Chrome and Edge open a window with a name, Mute, Leave and the way back, also by themselves when
somebody goes to another tab and the browser is allowed to. Safari floats a video. It is the picture itself and not
a drawn copy as in 1.x, so nothing has to be drawn 15 times a second, but it has no name over it. Without a camera
it is a still with the name. Firefox lets no page open one, so there is no button. Both show a shared screen, or
whoever spoke last.

**V11 is built.** It is RNNoise through `nnnoiseless`, the same version and weights as on the desktop, and as good at
it: [its numbers](../../rust/crates/media/internals.md#enhanced-noise-suppression) hold here too. It is a Wasm file of
its own, which only somebody loads who chooses it, and it runs beside the page. Its licence comes with it, and it is in
the [web client's inventory](../../rust/web/licenses/inventory.toml).

- The browser's own suppression is off only while the network runs. If its file isn't there whole within 10 seconds, or
  something else fails, the microphone is opened with the browser's, and the dialog says that it isn't what was asked.
- A voice comes 10 ms later with it.
- Voice isolation (V12) isn't there.

So only two really hang on Q1: finding the person (6), and Hush (7), which Q8 decides first. The transcriber's
runtime is Q1 as well, but on the server.

Not on the web, by the audit's own matrix: the system's sound without a tab, calls in the background, and the peer
mesh, which LiveKit replaces on every client (V05, V07).

## Decided

1. Our own client. The trial has passed.
2. The guest page may keep its token until the tab closes.
3. Every feature of 1.x is built. Only what the audit leaves open waits.
