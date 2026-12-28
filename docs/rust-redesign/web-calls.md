# Calls and meetings on the web: plan

Written 28 December 2026, against `rust/web-chat` (`cfbe6ef5`) and the server on `rust/meetings-calendar`. No
code yet. Where this disagrees with [the architecture](architecture.md), the architecture wins.

## Which LiveKit client

| | Brotli | What it means |
| --- | --- | --- |
| `livekit-client` 2.23.0, JavaScript, Apache-2.0 | 127 kB, measured on its minified file | Complete and tested. Alone it is twice the guest page's limit. [D5](architecture.md) doesn't list it as an approved dependency |
| LiveKit's Rust SDK | — | Links the native WebRTC library and has no build for browsers |
| **A small client of our own, in Rust** | Not known. Limit 60 kB, checked in step 1 | The browser does media, codecs, echo and congestion. What remains is one WebSocket, the peer connections, and coming back after a loss |

**Our own, if the trial in step 1 passes.** It needs about 15 of LiveKit's message kinds: no data channels, no
end-to-end encryption, no regions. It sends VP8, and shows VP9 and AV1 from others where the browser can. The
deployment pins LiveKit 1.14.1, so the protocol changes only when we change it. The risk is in reconnects and in
differences between browsers. If the trial fails, `livekit-client` takes its place behind the same interface, and
is loaded in the same way.

## What is downloaded, and when

The last measured build (run 52227740094) has 800 kB for the signed-in client, with a limit of 400, and 43 of
60 kB for the guest page, which has no lobby yet. So nothing here may join the first download except what
rings and the call bar.

| Part | When | Limit, Brotli |
| --- | --- | --- |
| Ringing, Join, the call bar | With the client | As small as it gets. It needs the client's own split first |
| **The call engine,** a Wasm file of its own that both pages use | The first Join. For a guest, while they wait in the lobby | 60 kB |
| Stage, device settings | With the engine | 60 kB |
| Meetings and transcripts | When first opened | 60 kB |
| Guest page with the lobby | At once | 60 kB, as today |

- The engine is a separate program and not a part that a splitter cuts out, because two different pages load
  it. It gets a grant and sends back states, levels and tracks. The price is a second copy of the allocator.
- `boot.js` gets one function that loads such a part. The page's policy stays as it is.
- The service worker doesn't fetch these parts ahead. It keeps them after their first use.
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

**2. Ringing.** A card over every view, with a sound, a focus that doesn't jump, Answer, Answer without camera,
and Decline. Push wakes a closed page.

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
Sound is offered only where the browser gives it. One person shares at a time, and the server decides.

**8. Guest page.** Name and company, device check, the lobby with its state, then the stage. It polls with
`watch`, and shows only what `GuestRoom` has. It says `denied`, `removed`, `displaced`, `left` and `expired` in
words that name nobody.

**9. Meetings.** Next and past, plan, change, cancel, invite people and roles, the door with who waits, guest
links that are shown once, the calendar copy, and the lock. Times are in the reader's zone, with its name.

**10. Transcripts.** The live text in the call, the list, one transcript with summary, corrections, search in
parts, export, and the operator's settings. Everyone in the call sees the notice for 3 seconds before any sound
is sent, and can keep their voice out.

## Rules for all of them

- **Play only identities that are in the newest `Call`.** Everything else stays silent.
- **A new grant for every connection.** The token that LiveKit offers for reconnecting isn't used, so that the
  server decides each time. The proxy's log leaves out the query, which has the token.
- **When `room` grows,** connect to the new room, then leave the old one.
- **While `report` is set,** send `calls.report` each minute, but only with a connection that really works.
- **One client ID for each tab,** held by a Web Lock. A duplicated tab gets a new one, or it would take the
  seat without a question.
- **Leaving the page** sends the leave with `keepalive`. The unload warning appears only for unsaved text.
- **An update of the client** waits until the call is over.
- **Only what is seen is received.** A tile asks for the size that it has, and a hidden page gets no video.
- **Tracks stop as soon as they aren't used,** so that the browser's recording mark tells the truth.
- Diagnostics get no names, tokens or addresses.

## Order of work

1. **Trial of the engine:** two browsers and a real LiveKit, sound and picture both ways, mute, a lost network,
   forced relay, a removed person, a new room. In Chromium and Firefox, and in Safari on a device. Passes under
   60 kB, or `livekit-client` is taken.
2. **Shared rules** in `client-calls`, with the desktop engine moved onto them.
3. **Joining, ringing, call bar, devices.** Voice only. Waits for the split of the client.
4. **Guest page.** Early, because its limit is the tightest.
5. **Stage, cameras, sharing, moderation.**
6. **Meetings:** list, planning, the door, guest links.
7. **Transcripts:** notice, opt-out and live text first, then the library and the settings.

Each step is one PR with tests for refusal, retry, two tabs, a restart, a takeover and access lost in the middle.

**Tests.** The [stage](../../rust/web/tests/real/stage.mjs) gets a LiveKit container, as the job `calls` has. Chromium
and Firefox have devices that aren't real, and a test reads from the receiver whether sound and pictures arrive.
Whether Playwright's WebKit can do calls has to be found out in step 1.

**Only real devices show:** Safari on a Mac and an iPhone, Bluetooth, a phone call that interrupts, echo between
two machines in one room, battery, and a strict company network.

## Missing outside the client

- **The proxy** on `rust/server-packages` sends `/call/guest` to the signed-in client, and has no way to
  `/transcribe/`. Guests and transcripts can't work until `site.conf` has both.
- **Codecs.** The desktop engine shares in VP9 or AV1 only if every client can show them, and asks for a list from
  each. The server has no such list. Without one, a desktop has to share in VP8, or some browsers see nothing.
- **`budget.mjs`** has to know the new parts. Now it counts every Wasm file that doesn't begin with `guest` as
  the first download.

## Not in this plan

From 1.x: noise suppression beyond the browser's own, voice isolation, backgrounds, picture in picture, and
turning the camera down on a bad network. Each would be a part of its own that loads later.

## To decide

1. **Our own client, or `livekit-client` at once?** Our own keeps to D5 and to the sizes. The other is ready now,
   and costs guests about 170 kB in all instead of about 100.
2. **May the guest page remember its token until the tab closes?** Now it stores nothing, and a check makes sure
   of that. Then a reload in the middle of a call means knocking again. 1.x brought people back. I'd allow the
   token and the browser's ID in `sessionStorage`, and delete both on leaving.
3. **Which of the parts that aren't in this plan** does the first release need?
