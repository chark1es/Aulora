# What's left in the Rust rebuild

Updated 28 December 2026, from the code and the open pull requests. Start here.
[The execution plan](execution.md) says who builds what and under which rules.
The full plan is in [the architecture decision](architecture.md), and every
feature is listed in [the feature audit](feature-audit.md). [Its state in every client](feature-status.md) is a page of
its own.

## Where things stand

**Nothing of 2.0 has been released.** The released app is 1.x, in TypeScript with Convex. All
milestones are being built in parallel. The server and all clients have nearly everything that 2.0
needs. Much of it is still in five bundles that aren't merged: the server (#389), the phones (#390), the web
(#391), the desktop (#385), and documents (`rust/engine-gaps`). **This page counts them as there.** M1 has had
its reviews, and those of M2 to M5 have begun.

CI has tested all of this with made-up data. **Nobody has used it on real computers, on real phones
or with real accounts at Google, GitHub or Apple yet.**

### The server

`rust/backend` has a module for each part:

| Part | State |
| --- | --- |
| Accounts, second factor, sign-in with providers, mail, roles, invites, bans | Done |
| Chat, attachments, people, notifications and push, "For you" | Done |
| Calls, meetings, guests, transcripts | Done. The transcriber is still the Python program of 1.x |
| Boards, notes, GitHub, Google Calendar | Done, without a test against the real services |
| Files with a history, Office, PDF, pictures and text, Google Drive, Docs, Sheets and Slides | Done, without a test against Google or in Microsoft Office |
| Administration, licensing, backups, restore, updates, Coolify | Done |
| Bots, their API, MCP and webhooks | Done, but [no program that runs bots inside the server](../../rust/deploy/README.md) |
| Import from 1.x | Done. Only rehearsals work until the last release of 1.x is named in `RELEASE` |

### The apps

| | Desktop | Web | iPhone and Android |
| --- | --- | --- | --- |
| Sign in, channels, conversations, threads, search | Yes | Yes | Yes |
| Pictures of people, the workspace's logo | Yes | **Missing.** Written in #325 | Yes |
| Files in messages | Yes | Yes | Yes. Sound and film play in the message, written in `rust/phones-playing` |
| Calls | Yes, but nobody hears why their camera goes off on a poor connection | Yes, with backgrounds and a small window | The same as on the desktop, and few settings. An iPhone can't share its screen |
| Meetings | Yes, with guests and transcripts | Yes, with guests and transcripts | Yes. Guests' links and the library aren't planned for phones |
| Boards, notes | Yes | Yes | Yes |
| GitHub, calendar, connected accounts | Yes | Yes | Yes |
| Files and Drive | Yes, with editing and marks in PDFs | Yes, to read. Editing isn't planned for 2.0 | Yes, to read. Google Drive is written in `rust/phones-google` |
| Notices, "For you" | Yes | Yes | Yes |
| Own account and settings | Yes | Yes | Yes |
| Administration, bots | Yes | Yes | Not planned for phones |
| Taking over what the 1.x app had | Yes | Yes | Yes |

**Written, and in none of the bundles** when this was read: `rust/web-pictures` (#325, being brought up to date),
`rust/phones-google`, `rust/web-end-link`, `rust/web-drive-history`, `rust/web-calendar-limited`, and two fixes in
`rust/documents-gate`.

## What is still missing

Sorted by how much people of 1.x would miss it. Small is a rule or a control, medium goes through several parts, and
large needs a program or a decision of its own.

| | What | Where | Size | State |
| --- | --- | --- | --- | --- |
| 1 | Pictures of people, one's own picture, and the workspace's logo (F08, R03) | Web | Medium | Written in #325 |
| 2 | Playing sound and film in the app (F04, M04) | Both phones | Medium | Written in `rust/phones-playing`, and not tried yet. Films of Drive don't play on phones |
| 3 | Bots whose code runs on the server (T05, T06) | Server | Large | Waits for Q2. They stand still after a move |
| 4 | Hearing that one's camera was lowered or turned off for the connection, and "Undo" (V14) | Desktop, phones | Small | Open. The engine has `View::reduction` and `Command::UndoReduction`, and only the web shows them |
| 5 | Settings for calls: push-to-talk, volumes, gate, noise, echo, mirroring, camera quality, joining with the camera (V10) | Both phones | Medium | Open. Only "Join muted" is there. What of it a phone needs has to be decided |
| 6 | Pasting a picture into a message (M04) | Android | Medium | Open. The field needs Java of its own for it |
| 7 | One's own messages on the right (D03) | Desktop | Medium | Waits for Q8. The web has it. Most parts of a message are as wide as the window there. The choice from 1.x doesn't come along either: `choices.json` hasn't got it |
| 8 | Sorting notes by title, or by when they were made (M09) | Both phones | Small | Open |
| 9 | Guides, settings and downloads on the website (P01, P03, P04) | Website | Large | Open. All 19 guides are about 1.x. Whoever moves a server has only [the README](../../rust/deploy/README.md) |
| 10 | Phones without Apple or Google are woken (N06) | Server | Small | Built, without the relay, and Android registers. [What it leaves open](../../rust/BACKLOG.md#what-unifiedpush-leaves-open) |
| 11 | Voice isolation (V12) | Desktop, web | Large | Waits for Q8. The desktop doesn't say that it takes something else |
| 12 | Sharing an iPhone's screen (V08) | iPhone | Large | Waits for the owner. By its code, [it probably never worked in 1.x](ios-client.md#sharing-the-screen) |
| 13 | A swipe from a conversation to its members, and more ticks under the finger (M01) | Both phones | Small | Open. The members are in the menu |

Nobody notices that the transcriber is still the Python program (H09, waits for Q1).

**The release matrix asks for more than 1.x had.** Of that, Google Drive on the phones is written, and nothing else was
found missing. Not asked for, and there on the desktop and the web: the pages of a PDF in a message, which phones only save
(medium, since they draw those of Drive already), and who reacted (small).

## Everything left, by milestone

| Milestone | Left to do |
| --- | --- |
| M0 · Prove the risky parts | Checkpoint B on real computers, the call between two devices (M0e), the live tests with Google (M0d, M0f), and the owner's sign-off |
| M1 · Desktop shell and import | What needs real computers: frame times, screen readers, input methods, several displays. [Each demand and its test](desktop-gate.md), also for the desktop's part of M3 and M5 |
| M2 · Accounts, sync and migration | The reviews' findings. The last release of 1.x in `RELEASE`, then a rehearsal with it |
| M3 · Chat and meetings | The reviews' findings. Two real devices in a call, and a forced relay on a real network |
| M4 · Work screens | The reviews' findings. Google Drive and Microsoft Office for real |
| M5 · Administration and rehearsal | The reviews' findings. Desktop packages with the owner's keys. The rehearsal with every client |
| M6 · iOS, M8 · Android | [What they lack](#what-is-still-missing), and Google Drive. Signed packages for the stores |
| M7 · Android spike | Passed on emulators. [Two real phones](../../rust/apps/mobile-android/README.md) are still to come |
| M9 · Web and guests | Pictures of people (#325). Real browsers, phones and screen readers. [Its plan](web-work.md) |
| M10 · Release 2.0 | 1.9.2 first, then [what a release needs](releasing-2.md#what-only-the-owner-can-provide). `desktop`, `android` and `ios` aren't ready in [`parts.json`](../../rust/deploy/release/parts.json), so nothing can go out yet |

[The plan](architecture.md#milestones-through-release) has the details and the conditions for each one.
After the fixes from the reviews, the benchmarks are [recorded once](execution.md#merging-and-review).

**Google Calendar** can also answer invitations, change a series or some of its times, and show when
others are busy. So far the server and the desktop have this, and the phones and the web follow. None of it
has met the real Google yet.

**Don't connect Drive sync to anyone's real files before a live test.** Known gaps are in
[the backlog](../../rust/BACKLOG.md#drive-sync-m0d-slices-3a-3b-and-4) and in
[the sync README](../../rust/files/sync/README.md).

## Needed from the owner

| What | What it's for | Needed when |
| --- | --- | --- |
| Mac, Windows and Linux desktops, and a server on the same wired network | Checkpoint B. Follow [the session runner](../../rust/checkpoint_b/README.md) | The sooner the better: if drawing or messages are too slow on real computers, much is built on it already |
| Screen readers and text input on those computers | Evidence still owed from the first desktop tests (M0a) | Same day as Checkpoint B |
| Two phones of different makers and an iPhone | [What a phone still has to show](../../rust/apps/mobile-android/README.md) | Before the apps go to testers |
| Whether 2.0 runs bots itself, and in which languages (Q2) | The bots that ran inside 1.x servers stand still after a move | Before the first server moves |
| Which runtime may ship for transcripts and backgrounds (Q1) | A transcriber in Rust, and backgrounds on the web | Before 2.0, or it keeps the Python program |
| Answers to the other [open questions](feature-audit.md#open-questions-for-the-product-owner) | Each one before the feature it affects | As they come up |
| A Google test project with two test accounts | Live Drive sync, the picker, Docs, Sheets, Slides and the calendar | Before real files are linked |
| A choice about Drive's 200 protected versions per file. Keeping replaced versions uses them up for good: [6 a day on a busy test file](../../rust/files/sync/README.md#what-a-busy-file-costs-in-pins), so it runs out in 16 to 30 such days | Drive sync | Before real files are linked |
| A GitHub App for tests, and a Windows computer with Microsoft Office | Checking GitHub, and edited Office files | Before 2.0 |
| [Keys, names and channels in the stores](releasing-2.md#what-only-the-owner-can-provide) | The release | Before the first preview |

## Carry on from another machine

**Set up**

1. Clone with full history. The benchmark checks and the tests of the old installers need it.
2. Install rustup (it picks the pinned Rust version by itself), Docker, and Python
   3.12 or newer, 3.13 on Windows. On Linux also install the packages in
   [the Rust README](../../rust/README.md).
3. Start the app from `rust/` with `cargo run --locked -p aulora-desktop`.
4. `rust/files` and `rust/web` are workspaces of their own. The tests of `rust/files` need Postgres
   and MinIO. Start them as [its workflow](../../.github/workflows/rust-files.yml) does. Those of
   `rust/backend` need Postgres too.

**Know before changing code**

- **Work in GitHub's CI,** not on the development machine. [The rules](execution.md#rules-for-every-package)
  apply to every package.
- **The benchmark goes stale** with any change under `rust/apps`, `rust/crates`, `rust/server`, `rust/m0b`,
  `rust/licenses`, `rust/.cargo` or to the root Rust manifests. `benchmark` and `identity-archive` are red
  until the next recording. Every other Rust check has to pass.
- **Use merge commits,** never squash. The benchmark's records point at commits.
- **The required check isn't enough.** It doesn't cover the Rust workflows. Look at those before merging.
- **The design is frozen** at
  [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html). Changes to it are
  logged in [the design audit](../../mockups/rust-app/DESIGN-AUDIT.md).
- **Smaller problems** are in [the backlog](../../rust/BACKLOG.md).

**What reviews kept finding**

- An answer that is missing or uncertain means refuse and record. It's never proof.
- Fakes and test judges were kinder than the real thing. Most serious bugs hid there.
- One worker passing says little. Test two at once.
- A test counts only once it has been seen failing without the fix.
- Try parsers on a large set of real public files, not just on fixtures.

**Not in Git:** the lead's private notes, review scripts and public sample files. Every bug they found
has a test in the repository. Accounts, keys and the address of the owner's Linux test server aren't
written down. Ask the owner.
