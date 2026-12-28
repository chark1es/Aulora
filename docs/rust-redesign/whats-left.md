# What's left in the Rust rebuild

Updated 28 December 2026, from the code and the open pull requests. Start here.
[The execution plan](execution.md) says who builds what and under which rules.
The full plan is in [the architecture decision](architecture.md), and every
feature is listed in [the feature audit](feature-audit.md).

## Where things stand

**Nothing of 2.0 has been released.** The released app is 1.x, in TypeScript with Convex. All
milestones are being built in parallel. The server and the desktop app have nearly everything that
2.0 needs. The web client and the phones have less, and most of what they lack is in open pull
requests. M1 has had its reviews, and those of M2 to M5 have begun.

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
| Files in messages | Yes | #276, #306 | Yes |
| Calls | Yes, with sharing and a small window on top | Yes, without the small window | Sound on the iPhone. Android: #324. Pictures: #342, #344 |
| People, joining and beginning conversations | Yes | Yes | #308, #339 |
| Boards, notes | Yes | Yes | #277, #287 |
| Meetings | Yes, with guests and transcripts | #252, #300 | Not begun |
| GitHub, calendar, connected accounts | Yes | #281, #312, #314 | Not begun |
| Files and Drive | Yes, with editing and marks in PDFs | Not begun, except files on cards and notes | Not begun |
| Notices, "For you" | Yes | #303 | Yes |
| Own account and settings | Yes | Yes | #296 |
| Administration, bots | Yes. Reading a bot's changes before it runs: #315 | Yes | Not planned for phones |
| Taking over what the 1.x app had | Yes | Not needed | #299 |

#348 combines #296 and #308, and #329 several of the web's.

## Everything left, by milestone

| Milestone | Left to do |
| --- | --- |
| M0 · Prove the risky parts | Checkpoint B on real computers, the call between two devices (M0e), the live tests with Google (M0d, M0f), and the owner's sign-off |
| M1 · Desktop shell and import | What needs real computers: frame times, screen readers, input methods, several displays. [Each demand and its test](desktop-gate.md), also for the desktop's part of M3 and M5 |
| M2 · Accounts, sync and migration | The reviews' findings. 2.0 doesn't wait for a move from 1.x. That needs its last release in `RELEASE`, and then a rehearsal with it |
| M3 · Chat and meetings | The reviews' findings. Two real devices in a call, and a forced relay on a real network |
| M4 · Work screens | The reviews' findings. Google Drive and Microsoft Office for real |
| M5 · Administration and rehearsal | The reviews' findings. The desktop packages and their updates (#273, #278). The rehearsal with every client |
| M6 · iOS, M8 · Android | The open pull requests in the table above, and then what they lack. Signed packages for the stores |
| M7 · Android spike | Passed on emulators. [Two real phones](../../rust/apps/mobile-android/README.md) are still to come |
| M9 · Web and guests | The open pull requests in the table above. The small window for calls, sharing sound, and backgrounds. [Its plan](web-work.md) |
| M10 · Release 2.0 | [The first release, step by step](releasing-2.md#the-first-release-step-by-step), and [what only the owner can provide](releasing-2.md#what-only-the-owner-can-provide). Nothing of 1.x has to come before it. `desktop`, `android` and `ios` aren't ready in [`parts.json`](../../rust/deploy/release/parts.json), so nothing can go out yet |

[The plan](architecture.md#milestones-through-release) has the details and the conditions for each one.
After the fixes from the reviews, the benchmarks are [recorded once](execution.md#merging-and-review).

**Google Calendar** can also answer invitations, change a series or some of its times, and show when
others are busy, on all clients. None of it has met the real Google yet.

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
