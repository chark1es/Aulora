# Rust backlog

## Open product performance item · receiver rendering before M3

The software renderer took 715 ms from delivery to the first visible frame
for one message. In a controlled CPU load window, remote paint p95 reached
289 ms. Before M3, repeat the [M0b measurements](../docs/rust-redesign/architecture.md#open-m0b-product-risk-from-rendering-under-cpu-load)
on reference hardware with and without background load. Evaluate coalescing
message inserts per frame, raising render priority and using GPU rendering
on real hardware in place of the software renderer.

Built since: messages that arrive together are applied in batches of at most 64
and drawn in one frame, the task that applies them runs at high priority, and a
frame's work no longer grows with the conversation. None of this has been timed.
The measurements above still decide whether it is enough.

## Desktop client (slices 6 and later)

- **The phones write down who has signed out on their main thread.** It is one empty file, and iOS and Android can end an
  app at any moment after it, so it has to be there at once. The desktop has a thread for it. If a phone's storage is ever
  slow enough to notice, do the same there (`Net::order` in `crates/account`).
- **macOS doesn't say whether a connection is metered** without an app that watches the network all the time
  (`NWPathMonitor`). Until then the search index also fills over a phone's hotspot. Low power mode stops it.
- **A film that plays while it loads has only been tried in CI,** where each system's own reader gets a short sound in
  parts. How it plays, and how it goes to a place that isn't here yet, needs the three real computers. If a player can't
  begin with the parts, it begins once all of it is here, as before.

- **On the web, a channel, a role or a board can be there twice** if the server gave no answer to several tries and
  somebody presses the button again. The page says that the server didn't answer, and sends another operation. The desktop
  and the phones send the same one (`Accounts::change`), and so does the web for new meetings and events (`Once`), also
  after the page was loaded again. The web's
  other commands all go through `act` in `features/identity`, so it can be done there once. It isn't yet, because the
  first download would grow by `aulora-account`, and it needs the list of commands that make something.

- **Exact reminders on Android.** From Android 12 on, a reminder of someone's own event comes in the ten minutes before
  its moment, and waits while the phone sleeps deeply. Exact alarms need `SCHEDULE_EXACT_ALARM`, which people have to
  switch on in Android's settings, or `USE_EXACT_ALARM`, for which Google Play has rules. Left out for 2.0.

- **Typing in a very long note on the phones, before 2.0.** In the part that both share, a letter takes 1.1 ms and a
  pause 3.0 ms on GitHub's machine. On the iPhone's simulator, a letter took 257 ms more in 500 paragraphs than in one,
  because the whole text was laid out again. A long text scrolls by itself now, and the check with a server fails if a
  letter takes a frame more. Not measured again yet. On Android 36 the app itself takes 3.3 ms for a letter in 500
  paragraphs and 1.7 ms in a few words, so the copies of the text that it makes for each letter can stay. How long the
  drawing takes only [a real phone](crates/notebook/README.md#how-long-a-letter-takes) can say. If a pause is too slow on
  a phone, read the text again only when someone leaves its fields (`Desk::read` in `screens`).
- **Typing in a very long note with a screen reader, on a slow computer.** Every frame describes the whole text to the
  screen reader again. That takes half a frame on a fast machine, so a slow laptop could leave out frames. Nothing to
  do now. If anybody says that typing is slow, look at this first: keep the description of the lines that didn't
  change, as `input/shape.rs` does for shaping. The numbers are in [the notes' README](crates/notebook/README.md).

## Phones (M6 and M8)

- **Only real phones can show** whether carrying a card feels right: how long a finger has to stay at the edge before
  the next column comes, how fast the cards scroll near the top and the bottom, and, on an iPhone, whether the names of
  the columns open under a finger that stays on them. The times and sizes are in
  [`board::drag`](crates/screens/src/board/drag.rs) and [`wall.rs`](apps/mobile-android/src/ui/wall.rs).
- **The same goes for the ticks** and the swipe to the members: whether they are too many, or too easy to do by mistake.
  Every tick is the same now. A stronger one for sending could be worth a try.
- **Previews of HEIC photos in Drive, after 2.0.** Drive keeps such a file as it is and says that it has no preview. The
  iPhone's photo library gives a JPEG instead. Whoever picks a HEIC as a file can only save it.

## Desktop shell (M1)

- **Menus from a right click** are drawn by the app, not by the system. GPUI 0.3
  has no API for native context menus, and showing one runs a nested event loop
  while GPUI's state is borrowed.
- **Shortcuts** follow the key's name and not its place (I-15), because GPUI 0.3 doesn't
  pass scancodes on. So on Linux, Shift with a digit works only on the keyboard layouts
  listed in `Shifted::named`, and does nothing on others.
- **Keys inside a field or a page can't be changed,** such as those for copying, for bold in a
  note or for the zoom of a file. They aren't in the registry. Settings refuses the usual ones
  for a command, by a list of its own.
- **Unsent messages** in the sample live only in memory, so quitting asks before
  it loses them. That question goes away once `account` stores drafts.
- **Logging out on Linux** asks through the desktop portal, which GNOME and KDE have.
  A desktop without its `Inhibit` part ends Aulora without a question, and unsaved
  work is lost there. Nobody has tried it on a real desktop yet, so check it at
  Checkpoint B. On macOS Aulora cancels the logout and asks. Windows waits for the
  answer and shows the reason.
- **Back from the tray,** conversations and notes go on in the same field.
  Boards, Drive, GitHub and Calendar begin where their pages do. Each needs `Screen::part` and `Screen::come_back`.
- **A tab let go outside its window on Wayland** goes to the window that the
  pointer enters within 0.2 seconds, and otherwise gets a window of its own.
  Wayland says neither where windows are nor where a drag ended, and GPUI's raw
  surface doesn't either. The tab is never lost. "Move tab to next
  window", in the tab's menu, is the certain way.
- **Only real computers can show** whether a tab dropped on a second display opens
  there on macOS and Windows, whether the question after Quit in the Dock comes to
  the front, whether a link raises its window on Wayland, and what happens if
  Explorer stops answering at the moment when Aulora asks it about the tray icon.
  The same goes for a clipboard that another app holds on Windows, or that a
  Wayland compositor doesn't give: "Copy" for work that couldn't come along then
  has to say that it failed, and keep the work.
  Check these at Checkpoint B.
- **A maximized window on Windows** that goes back to its normal size and closes
  within a quarter of a second reopens maximized. Until then it could just as well
  have been minimized.
- **The tray icon** is a simple drawing of the mark. Release packaging should
  supply the real one.

## Missing Xvfb screen samples in the native client benchmark

All [twelve attempts on Ubuntu 22.04](evidence/m0b/README.md) recorded
painted rows but no screen samples. The separate Ubuntu 24.04 CI diagnostic
recorded both. Before using these runners for latency comparisons, check
whether the frame marker reaches the Xvfb root window and whether the
[frame sampler](crates/ui-gpui/src/chat/live.rs) samples it at the expected
coordinates. Preserve the registered trial limits and report missing samples.

On 28 December nine `benchmark` captures on Ubuntu 24.04 sampled every message in
both clients, with the same sampler. The registered series also gives each Xvfb a
mount namespace of its own, which has not run on that image yet. A rehearsal of
[the recording workflow](../.github/workflows/rust-recordings.yml) on an earlier commit
shows whether the samples were lost to the old image or to that isolation.

## Sync journal lock can outlive its owner (M0b)

[The M0b journal](crates/sync/src/journal.rs) releases its lock only by closing
the file. On macOS and Linux a process that starts at that moment holds a copy
until it runs its own program, so opening the journal again can fail. Unlocking
the file explicitly fixes it, as [the client store](crates/storage/src/sqlite.rs)
does. Not fixed here, because that store replaces the journal when the clients
are integrated.

## File revision log (M0d)

From the reviews of [the file log](files/README.md). Not built.

- A store that answers a listing with endless distinct cursors is followed
  forever. Cap the number of pages.
- Publishes on one busy file run out of their ten retries: 15 of 80 in one
  review and 21 of 100 in another (DeepSeek). All succeeded when sent again.
  Retry more, or queue on the head before taking the serializable snapshot.
- The editor's 3,000,000 element limit refuses a workbook a little over 2.1
  times the largest in its corpus (1.38 million elements). Raising it needs a
  memory measurement first.
- When a running server can't reach its storage, the log only says "no answer or
  a refusal". Its requests go through `outbound`, which gives no reasons on
  purpose, because a library's text can hold a URL with a signature. The doctor
  and the backups do say why. To change it, `outbound` needs a few fixed reasons.

## PDF highlights (M0d)

From building [the PDF editor](files/README.md#pdf-highlights). Not built.

- Encrypted files are refused, owner-password-only ones included: 23 of 1,134
  corpus files. Editing them needs decryption in the editor.
- Files that other viewers open by rebuilding the cross-reference are refused:
  41 of 1,134. Editing them would mean writing a whole new file.
- A highlight is not added to a tagged file's structure tree.
- Acrobat has not opened any output.
- An annotation that was saved can't be removed or changed.
- Text that only a font program explains reads as unknown.

## Web client: starting without the server

A page that is open goes on without its server. One that starts without it says that it can't reach the server, tries
again by itself, and shows nothing that is stored. 1.x is the same, so 2.0 doesn't wait for this (28 December 2026).
The files of the client are there already, from the service worker.

What it would take:

- **Who is signed in.** Only the server says that today. The browser would have to keep it, and it has to go with signing
  out, also in other tabs, and with another account.
- **The lease.** The store opens only after the server has let the account in. It would open under the lease that it
  has, which ends after 14 days, and then hide everything.
- **A frame without facts.** The rail, the list of channels, rights and names come from streams that aren't stored. They
  would have to be, and the pages would have to say how old they are.
- **What can be done meanwhile.** Writing and sending would wait, as they do in an open page. Everything else would have to
  say why it can't.

## Web client: a new room of a call while the window has no focus

Every line to a call opens the microphone anew. Firefox answers `getUserMedia` only once its window has the focus, as
[its own report](https://bugzilla.mozilla.org/show_bug.cgi?id=1195654) says. That one is old, and nobody has tried a
Firefox of today. If it is still so, and the server moves a call to another room, or a line has to be made again, while
somebody works in another program, nobody hears them until they come back, and neither side is told. Found by reading on
30 December 2026. Our tests can't show it, because Playwright's pages always have the focus.

Left open, because the cure changes who holds the device: `Desk` would open the microphone once for each call and lend
it to its lines, as the guest page does with `Call::send`. The filter, muting, another device and switching it off after
the call all hang on that, so it needs a try with a real Firefox first.

## Web client: a correction of a transcript when its reader loses it

Whoever may not read a transcript any more loses what they were just writing in "Correct what was said" without a word.
Everything else that somebody writes comes back to be copied. It is one spoken sentence, and the page asks before it
closes, so 2.0 doesn't wait for it.

## Files section of the native apps

1.x has none of these, and the feature audit asks for none.

- **Tabs of a Google Doc** can be opened and changed, but not added, renamed or removed. The server takes all three
  (`GoogleChange::AddTab` and the two after it).
- **A full workbook of 10,000 × 100 cells can't be opened.** A million numbers are 78 MiB as the server sends them, and
  [a view holds at most 64](backend/src/files/engines/view.rs). It says so, and to save the file and open it in another
  app. Sending the cells of a file in parts, as those of a Google Sheet come, would solve it.
- **Fonts, styles and rules for colours** can't be chosen or made in Aulora. What a file has of them stays, and rules for
  colours aren't drawn. The engine can set a font already.
- **Links in presentations** are neither shown nor made. In Word files and Google Docs both work, but a link that was made
  as a field in an old Word file reads as something that can't be edited.
- **Widths and heights** change by a step with a button. Pulling the edge of a column would be quicker, and so would choosing
  a whole column by its letter.
- **Formulas are written in one way everywhere:** `=SUM(A1,1.5)`. Excel in Germany wants `=SUMME(A1;1,5)`.
- **The region is that of the device.** Neither a person nor a workspace can choose another one, and the other pages of the
  app write days in one way for everybody.
- **A cell whose text is bold in only a part of it gets one look with any change**, also if somebody changes a few
  letters, where Excel keeps the rest. The app says so before. Only the look is lost and never the text, and keeping it
  needs formats for parts of a cell in the engine, the API and the app.
- **Pictures in a Google presentation** are boxes with their names. Google gives only addresses to them that end soon, so
  the server would have to fetch each one and pass it on.
- **Drawings of Windows (EMF, WMF), GIFs and turned pictures** on a slide are boxes with their names too.
- **Two versions side by side, beyond the desktop.** The desktop compares both and makes one of them. The browser and the
  phones keep one, or both as two files. What to compare and which steps that takes is in `aulora-client-edit`
  (`compare`), so they only need to draw it.
- **What the comparison doesn't take over:** formats other than that of a number, pictures and widths, which stay as
  in the version that the new one begins with, and paragraphs more or less in a table, lines more or less on a slide
  and whole sheets. For those somebody has to begin with the version that has them, or keep one as a whole.
- **Google documents beyond the desktop.** If somebody else was faster there, the desktop shows what was typed beside how
  it reads now, and takes single changes. The browser and the phones show it without marks. What to compare is in
  `aulora-client-edit` (`meanwhile`).
- **What that doesn't take over:** formats other than that of a number, and whole paragraphs, rows, slides and tabs
  that were added, moved or deleted. It says what was done, and somebody does it again.

## Larger files in Drive

A file has at most 100 MB (`MAX_FILE` in `backend/src/files/mod.rs`), which is short for a phone's film. Uploads come in
parts of 4 MiB and downloads go out in parts of 1 MiB, and stored files are sealed in segments of 1 MiB already. What
holds the limit is everything between an upload and a version, which has the whole file in memory, up to three times:

1. **Saving** (`attachments::take`, then `stage`, `seal` and `upload` in `files/src`). The parts of the upload would have to be
   opened, digested and sealed one after another. The digest is an HMAC over all bytes and has to be known before the first
   segment is sealed, because each is bound to it, so that means reading the upload twice.
2. **Storing** (`Storage::put`). One request carries all of it. Larger ones need an upload in parts to the bucket, with
   `If-None-Match` at its end, and somebody who takes away what was begun and never finished.
3. **Checking it afterwards** (`load`). It is read back whole. Segment by segment does as well, and so does a restore.
4. **The type check and the place question** (`Format::check`, `tells.rs`). Films, sounds and `other` need only a few bytes.
   Office files, PDFs and pictures should keep today's limit, since the engines need all of it.
5. **Copies**: restoring an older version, a copy without the place, and a file from Google Drive. The first two could share
   the stored object or go through in parts. Google's comes in one answer of at most that size.
6. **The time.** A save is one request, and sealing 2 GB twice takes longer than one may. It needs a job, or an answer
   that the client asks for again.
7. **Seats and quota.** Four changes at once hold 100 MB each. In parts, a place would cost a few MB.

Then `MAX_FILE` can be 2 GB for what nothing opens, and an operator's lower upload limit counts as today.

## Drive sync (M0d slices 3a, 3b and 4)

**Only a test with real accounts closes these.** The [sync engine](files/sync/README.md) has run only against its
fake, and the [Google adapter](files/sync/google/README.md) only against a fake of the HTTP API. What Google itself
[still has to show](files/sync/google/README.md#owed-live) needs the owner's accounts.

**Pins on busy files.** By the measured 6 to 11 a day, a busy file uses up 120 of its places in 11 to 20 such days, and
[keeps the last 60](files/sync/README.md#what-a-busy-file-costs-in-pins) for what Aulora itself displaces. The next long
run of `ordinary.rs` has to say how long those last.

**Left as they are.** None of these loses a version or shows one to somebody who may not read it:

- A head that every read hides can be pinned and captured, then imported again. Its bytes are then in the log twice, on a
  branch nobody needs.
- The adapter does not combine redundant reads, and holds a chunk in memory twice. That costs requests and memory.
- The simulations drive no supplied bytes and no disconnect. Those have only their named cases.
- The observation ledger only grows, by about one or two head reads an hour for each link. A proof gets each content
  once, but Postgres still reads all rows for that. An observation also makes a log commit that began before it start
  again. Neither has been measured on a file that is busy for months.
- After a takeover, the tests' Drive forgives an upload that is sent again without asking what arrived, if both sends
  have the same millisecond. It can't tell it from the first worker's late bytes there, and would accuse a right engine.
  Without a takeover it notices.
- `disk::Save::beside` holds a free name with an empty file until all of a file is there, so that can stay if the app ends.
  Nothing calls it any more: downloads have `download`. Whoever needs it has to do it like that.
- In a Google spreadsheet, old marks are known by the entry in their value, and not by the journal as in a Doc. They carry
  random IDs under a key of our own, so only somebody who copies one on purpose could lose their copy. The journal forgets
  after a month, and up to 130 marks could then stay in a spreadsheet for good.

**Later, not for 2.0:** putting a file that began in Aulora into Google Drive and keeping it linked. Today a link begins
with a file that is picked there.

## Checkpoint B harness problems

Found while building the [session runner](checkpoint_b/README.md). The files are
M0b inputs, so fix them with the next recording. The runner works around all
four without changing them.

### Checkpoint B runbook debug server

[Step 2 of the owner runs](server/README.md#owner-runs-for-checkpoint-b) starts
`target/debug/aulora-server`. The plan requires release builds.

### Checkpoint B runbook Host prompt

Step 4 and the prompt in [hardware.py](m0b/hardware.py) say to answer the Host
prompt after 1,000 deliveries and acks. That closes the ingress while both
desktops are still capturing. They log `disconnect` and the reducer rejects the
run with `trace interrupted`. Reproduced by starting the Host and one desktop and
pressing Enter: the desktop log went from no `disconnect` lines to four. Answer
the Host prompt only after both desktop captures have stopped.

### Reference reducer does not check the window or refresh rate

`viewport` in [reduce.py](m0b/reduce.py) only requires both desktops to report
the same size outside Xvfb. `run.py --reference` accepted 1440 by 1800, while the
plan requires 1440 by 900 logical pixels. Nothing checks the 60 Hz refresh.

### The runbook's Python floor is too low for M0b on Windows

[The qualification runbook](README.md#reference-hardware-qualification-runbook)
asks for Python 3.12.4 on Windows. Before 3.13, Windows' `time.monotonic` ticks
every 15.6 ms, and [observer.py](m0b/observer.py) times its probes with it, so
its 1 ms round-trip requirement can't be met. M0b needs Python 3.13 or newer on
Windows.

### Checkpoint B runner: Windows process ownership

The [session runner](checkpoint_b/README.md) stops Windows processes with
`taskkill`. Owning them in a job object would guarantee none survives it.

### Checkpoint B runner: abandoned temporary copies

A Host killed while judging leaves a temporary copy that someone could reduce by
hand. It is labelled `NOT-EVIDENCE.txt` and removed when the Host next starts,
but nothing stops it being reduced before then.

### Clock probes stop after 600 bursts

The desktop probe loop in [evidence.rs](crates/sync/src/evidence.rs) and the
observer's in [observer.py](m0b/observer.py) end after 600 bursts, about ten
minutes. A hand-timed run that takes longer loses its final bursts.

## Evidence-tooling hardening (non-blocking)

Record further parser strictness findings outside the [honest-operator threat
model](README.md#threat-model) here. They do not block qualification.

The owner made this decision on 16 December 2026.

### Round 14 final check

#### Log parsing and fixtures

- (Astra) (Opus) Python 3.13 treats `U+11DE0,1,2,3` as diagnostic and Rust 1.100.0 as malformed.
  Unicode versions can differ on new digits (`char::is_numeric`). Only malformed input is affected.
- (Opus) Check first native driver logs for “Rendering…”, “Output…” or “Presenting…”.
  Bare case-insensitive reserved prefixes on stderr cause a visible capture failure.
- (Opus) Add GPUI’s `viewport Size { 1440px × 900px }, scale N` to the diagnostics
  fixture alongside `viewport 1440x900, scale 1`.

#### Windows capture

- (Opus) The importer rejects presented frames with `msUntilDisplayed == 0` as
  “unknown display outcome”. This predates round 14 and remains unobserved.
- (Opus) The diagnostic-only `--dxgi-check` writes `capture-error` on a single
  transient `GetFrameStatistics` failure.
- (Opus) Warn in the runbook that PowerShell 5.1’s `2>` can produce UTF-16 or
  wrapped error records in the app log. The importer safely rejects both.

#### Import and qualification checks

- Log-to-binary binding is procedural: summarize cannot prove a log came from qualify.py --capture (Opus).
- **Prune versus orphaned compilers.** Operators must wait for compilers from all commits to exit and protect trees needed by retained older manifests before pruning.
- **No fsync before publish.** After power loss, verification rejects a truncated tree and the operator must delete it by hand before rebuilding.
- (DeepSeek) `presentmon.py` checks `tid` and ETW timestamps only for the app’s PID.
  It ignores malformed values in those fields for other PIDs.
- (DeepSeek) `presentmon.py` accepts duplicate `dxgi` records and rejects duplicate
  `qpc` records only incidentally. Raw mode in `summarize.rs` ignores both duplicates.
- (DeepSeek) `qualify.py --record` skips the `source_revision()` recheck after `prepare()`.
- (DeepSeek) `presentmon.py` can print margins before per-frame interval and
  ordering checks fail.

### Qualification tooling

- (Astra) (DeepSeek) (Opus) `--check`, `--smoke`, `cargo metadata` and the `Reduction` test honor `RUSTC`, wrappers and `rustc` on `PATH`. Native release builds strip overrides and set `build.rustc` to the absolute pinned path, so evidence is unaffected.
- (Opus) CI installs only Rust 1.100.0, so `test_cargo_ignores_toolchain_override` never exercises a second toolchain. The absolute path pins the compiler and the Cargo-level `profile-rustflags` test checks that protection.
- (DeepSeek) `build.json` has no schema version, so older manifests get a generic “differs” error. Verification still rejects them and binds each manifest to its revision.
- (Astra) (Opus) A writer racing the pre-launch hash check and execution would have to guess a fresh path inside a private `0700` directory. Such interference falls outside the honest-operator model.

## Post-quantum key exchange for all connections

Before 2.0, if it is small. Nobody has sized it up yet.

Someone can record a connection today and read it once there is a large enough quantum computer.
`rustls` has a key exchange against that, but not with `ring`, the provider of every connection
in the workspace. Since 0.23.48 it marks `ring`'s default provider as deprecated for that reason,
and since 0.23.49 also `ClientConfig::builder()` and `ServerConfig::builder()`, which choose a
provider by themselves. The workspace has 0.23.48. So the next update brings Clippy errors wherever
these are called, and this is best done together with it.

- The provider that has it is `aws-lc-rs`. It brings C and assembler for every system and phone,
  licences of its own, and more to download.
- One provider has to serve all: the server, the apps' connections, and LiveKit's in
  [trust.rs](crates/media/src/livekit/trust.rs), which takes what the process already has. With two
  in one build, `rustls` can't choose and ends the app at the first connection.
- The sound and pictures of calls are encrypted by libwebrtc, which this doesn't change.

## Many devices at once (M5 benchmark)

A change that concerns everybody holds up 1,000 devices for 0.6 seconds at most, and after an update of the server they
have opened everything again after 3.4 seconds. [One goal is missed by a little](evidence/m5/devices.md): meanwhile
somebody else waits 521 ms (95%) and not 500. Still to be measured: the same with messages in the channels, different
rights, and the questions that an app asks when it starts. The label `rust-devices` on a pull request measures it.

## Ranks and limits that the server leaves out

Both are from the second security review, and neither lets anybody read more.

- **Ranks when a channel moves.** Whoever manages channels everywhere can move a channel out of a category, or delete the
  category, and then its exceptions don't count there any more: also one that names them, or a role above them. That was
  chosen, because they need the right in both places, and the audit log has it. The same right takes anybody out of a
  private channel, also somebody above them. Asking for ranks there too would keep moderators from sorting channels.
- **Short questions of strangers.** A made-up token of a session, a bot or a webhook costs one short read of an index, and
  nothing counts these for an address. They write nothing and keep nothing. If a server ever has to stand a flood of
  them, count them in the memory of the server: a limit in the database would cost more than the read.

## Half-sent messages on many sockets

After 2.0. A signed-in account can hold 64 MiB with half-sent messages on 64 sockets, because a socket takes commands of
up to 1 MiB. Taking large commands only over HTTP would close it, where a request needs a place before it is taken in,
but that changes the protocol.

## What UnifiedPush leaves open

A phone without Google's services is woken by another app on it: see [the Android app](apps/mobile-android/README.md)
and [what the server sends](backend/src/notifications/README.md#what-leaves-the-server).

- **A distributor that wants to know the server** takes pushes from that one only, and the app has one registration for
  all workspaces. So the others can't wake the phone through it, and the settings say so. It would take a registration
  for each server
- **No real phone and no real distributor have tried it.** On the emulator a stand-in does what the protocol says
- **A phone that sleeps deeply** lets the app use the network only while the distributor holds on to `WakeService`. The
  stand-in doesn't, because the emulator doesn't sleep.

## Colors of a call that aren't BT.601

A picture in a call is light and color in one of several ways. All apps here read every one as BT.601 with
light from 16 to 235, which is what they send themselves. A canvas in Chromium comes in BT.709 from 0 to 255, and
then 00c800 is 01fd00 on a phone. Dark parts have to turn black like that, and light ones white.

**Who sends one:** the web client of 2.0, for a camera with something behind the person. `cover.js` makes each of its
pictures from an `OffscreenCanvas`. That one isn't measured yet. It is to be put right where it is sent, so that no
app has to know about it.

**A screen shared from a browser is right.** Measured on an emulator with Android 16 at de1f48885, with a real
`getDisplayMedia` in Chromium, as sent and as shown:

| | black | white | green | gray | what Chromium says of the track |
|---|---|---|---|---|---|
| a tab | 000000, 000000 | ffffff, ffffff | 00c800, 00c801 | 808080, 7e817e | I420, narrow range, `bt709` |
| a whole screen | 000000, 000002 | ffffff, ffffff | 00c800, 00c801 | 808080, 82807e | I420, narrow range, `smpte170m` |

The green of the tab is what BT.601 gives, although Chromium says BT.709. Nobody has looked into why. So 2.0 gets
no change of ours to `webrtc-sys` for this.

If it is needed one day: WebRTC's decoded frames have it (`webrtc::VideoFrame::color_space()`), but `webrtc-sys`
0.4.2 has no function for that. It would go to the apps in `Planes`, with BT.601 as before if nobody says anything,
and from there into `rgbx` of the Android app ([canvas.rs](apps/mobile-android/src/canvas.rs)), the iPhone's
buffers and `write_bgra` of the call engine, which the desktop uses.

## Verified links that open the phone apps (A09)

**Today, as in 1.x:** the browser returns from a provider to `aulora://auth/callback`. On Android another app can
claim that scheme too, but the code in the link works once, for two minutes, and only with a verifier that never
leaves the app that began. On the iPhone, the system gives the answer only to that app.

**What verified links need:** the app lists every domain when it is built, and each of those servers publishes
`apple-app-site-association` and `assetlinks.json`. People choose their own domains, so a build from the stores can't
know them. A common domain of the project's would work, but every sign-in would pass through it.

**Proposal:** don't build them. Take `Return::Link` and `/auth/return` out before 2.0, because no client asks for them,
and note at A09 that they were dropped. An operator who builds their own apps could add them later.

## Phones have no backgrounds in calls

1.x has a blur and pictures behind the person only in the browser and on computers, and so has 2.0. On a phone the
camera of someone who hid their room elsewhere stays off until they have agreed that it may be seen. With
`crates/person` a phone could do it too. First measure its time and warmth on real ones, and leave out every other
picture as computers do.

## The hour that comes twice in autumn

A form for an event or a meeting keeps the exact moment that it began with. Whoever chooses another time in the hour that
the clocks show twice gets the first of the two, on every client, and nothing asks which one they mean. That is one hour
of one night in a year. If somebody needs it, the form can offer both where `day::moment` says `Moment::Twice`.

## A meeting that another host opens to everybody

Somebody writes the description of a meeting for invited people, and another host opens it to its whole channel
meanwhile. The form takes that over when it is saved, and doesn't say so.

**Why it stays:** the other host wanted it, and may do it a moment later too. The clients all behave the same.

**Proposal:** let `Form::follow` in `client-connections` name it among what a person has to look at, and give the web,
which has its own, the same sentence.

## Files that a bot owns

Whoever gives a bot a new token takes over what the bot made itself. If somebody has shared their work with a bot by
editing a file of the bot, the next one who holds it reads that too. For conversations, boards and files of others the
bot leaves instead ([bots](backend/src/bots/README.md)).

**Why it stays:** a file needs an owner. Handing it to somebody who edits it would take the program's own file away from
it with each new token, and the bot's page can't show today which files those are.

**Proposal:** once the apps list what a bot owns, let whoever makes the token choose what goes along.

## What a page of a PDF says on a phone, after a failure

A screen reader hears the number of a page and the words on it. If the request for the words fails, it hears only the
number until the app asks for the picture of that page again (`screens/src/drive/paging.rs`). The web says that the
words are missing, and asks again. A phone would need a time for that, which its pages of a PDF don't have yet.

## Search results after a long break

An open search follows every message that is changed or deleted. If a device missed so many events that the server sends
a new snapshot of a channel, that has only the newest messages. An older result that was deleted in the meantime stays on
screen until somebody searches again.

**Why it stays:** nothing in a snapshot says so, and while the search still fills its index, one comes for each channel.
Asking the server about the results each time would cost far more than it helps.

**Proposal:** ask once for the results that are shown, after the connection has been gone and the snapshots are over.

## What is said to one person while another view joins

If a second view begins to follow the person's own stream, the connection asks for a snapshot, and takes no event of that
stream until it comes. An event in those milliseconds is in no snapshot. Rights, conversations and counts are asked for again
then, and so are notices. A connected account, an event at Google or a comment on its way is read again with the next event
or the next connection.

**Proposal:** let `Connection::subscribe` go on with the events that it has a place for, also while it waits for a snapshot
that only the new view needs. Every view already skips what it has.

## What a device can't read of its own words

A store that can't be read for a while counts as unread. Nothing is written over what it has, and it is read again. Some
small things are left as they are:

- **A draft of a board or a note that is damaged for good keeps its message.** The app says that it tries again, and
  nobody can throw the draft away. In Drive somebody can (`Drive::start_without_draft`). Boards and notes need such a
  choice too. Until then, what somebody writes in that place is only in memory and is lost when the app ends, also on a
  phone for its unsaved settings, notes about people and new names of files (`screens/src/keeping.rs`).
- **"Discard changes" can take older words along that came in the same moment.** Settings, notes about people and cards
  join words from an earlier start with what is typed, once the store can be read again. If somebody holds the button
  just then, both go. They wanted to discard something there, and it takes a store that couldn't be read at first. Only
  a question would help, with every "Discard changes".
- **Drive's list of files with unsaved words can be damaged itself.** Then a new one takes its place, and the person is
  told. The drafts are still there, but each is only found when somebody opens its file.
- **If somebody has left a workspace and that list can't be read, erasing waits until it can.** Nothing of the workspace
  is on screen meanwhile. Erasing without it would take unsaved words along that nobody was offered.
- **A slot that opens, but whose text this version doesn't understand,** counts as empty in the unsaved notes about
  people, in unsaved settings and in what a phone keeps of new channels. Only this app writes there, and the store finds
  everything that is damaged, so it takes going back to an older version whose format is another one. Change such a
  format only with a new name for its slot.
- **Drafts of comments and forms for Google and GitHub:** if two changes wait for the store when it finds older words,
  the second one is written over them there. The app has them in memory by then and writes both a moment later, so they
  are lost only if it ends in between. Refusing the second write would join the older words twice.

## What waits at GitHub, past a thousand

GitHub gives at most a thousand results of one search. The queue reads all of those. If somebody has more reviews or
assigned issues than that, the rest isn't shown and nothing says so, but nothing that was known goes away either.
**Why it stays:** nobody works through a thousand reviews in a list, and saying it needs a new field in `GetQueue` and
words in all clients.

## A comment that isn't stored yet, after GitHub was disconnected

If a browser can't store a comment, the page of its issue shows the words until that works. Without a connection to
GitHub that page only asks for one, so the words aren't shown until somebody connects again. They aren't lost while the
page stays open. **Why it stays:** it takes a full disk and a disconnected account within the same moment, and the page
says already that the browser can't store anything.

## A comment that the server refused, while the disk of a browser is full

A page says that a comment wasn't sent when the server refuses it, and gives the words back. If the browser can't store
that, and the page closes before it can, the next start only finds that the comment was on its way, and asks the server
once more under the same ID. If the reason is gone by then, the comment is posted. **Why it stays:** the browser can't
write down anything at that moment, the page says so and asks not to be closed, and a refused command leaves no trace on
the server.

## Words written while an account is being deleted

The desktop asks before it deletes an account, and looks once more after the password: whatever was written since the
question is asked about again. Between the request and the server's answer, which is mostly less than a second, somebody
can still write in another window, and those words go with the account. A message that was waiting can also still leave
then. While somebody signs out, and while the app looks before a deletion, the windows take nothing and nothing leaves.
After that a deletion needs the connection, and its page for a password: the server can refuse it or not answer, and then
the account goes on. A cover that goes away again after such an answer would solve it.

## What a phone's store refused before a session ended

If a phone can't write something down, such as because it is full, the text is only in memory. The desktop keeps such words
when a session ends, and offers them after the next sign-in. The phones keep them only until then: another sign-in has
another number, and `Client::forget` drops the words of the old one, also those that were rescued before. They are never
shown to anybody else. **Why it stays:** it takes a refused write and a lost session before the next try, and the pieces
would have to be kept by server and person instead of by number, as in the desktop's `Piece`.

## A mention in one of more than 180 channels

An app follows the counts of 180 channels. Those that somebody is in go first, and of those the ones where something
happened last, so also a new one. It asks for the others once a minute, and a mention in one of them is announced that
much later. It isn't lost, and the phones' pushes don't depend on it. **Why it stays:** to be told at once, the server
would have to write to the person's own stream for each mention and each direct message. That is one more event for
everybody whom a message calls, so it needs a measurement first.

## Old changes after a restore

Boards, cards, comments, notes, folders and tags count their changes from 0, each by itself. A restore brings the old
counts back. If a device has a change that it began with a count from after the backup, and others change the same thing
as often as before, the count fits again. Then the change goes over theirs without a word.

**Why it stays:** it takes a restore, a change that waited on a device, and the same number of changes since. The counts
can't simply go on behind the current time, as streams and versions of files do. The history of a note goes by them
(`notes/history.rs` deletes everything a fixed number behind), so the next change of each note would delete all of it.

**Proposal:** the server says since when its data counts (`streams_from`), a client sends that with a change that waited,
and the server refuses one from before.
