# What's left in the Rust rebuild

Updated 28 December 2026. Start here.
[The execution plan](execution.md) says who is building what right now.
The full plan is in [the architecture decision](architecture.md), and every
feature is listed in [the feature audit](feature-audit.md).

## Where things stand

The rebuild is still in its first milestone, M0, which proves the risky parts
before the full app gets built. The released app is still 1.x, in TypeScript with
Convex. Nothing from the rebuild has shipped.

**Rust clients today**

| Part | State |
| --- | --- |
| Tabs with per-server reopen history, hidden panes in All tabs, splits, server switcher, Jump and keyboard control | Works, on sample data |
| Offline desktop restart | Move tabs between windows on one server by drag or Jump. Quit restores up to eight windows with size, position where supported, server, splits and tabs. Drafts and messages stay in memory |
| Themes | Dark, light and follow system persist on desktop. Platform checks remain |
| Desktop shell services | Text size from 80% to 250%, reduced motion, tray and close-to-background, macOS menus, `aulora://` links, one running app, context menus and a redacted diagnostics log. Built and tested in CI, not yet tried on real desktops |
| [Adding a feature](../../rust/crates/ui-gpui/README.md) | A feature registers one module and gets tabs, links and restart. It can replace its sample screen with live data |
| Offline conversations | Sample channels and direct messages share per-server drafts and local sends. All ten chats support Reply, Copy and editing messages you sent locally. Design also supports reaction toggles and opening the sample guide |
| Workspace search | Jump to a message, draft, roadmap passage, card, note, sample review, meeting or calendar entry. Find steps through matching messages and roadmap blocks |
| One test conversation | Works live against the Rust server: sending, retrying, reconnecting, unread messages |
| Roadmap, field guide and call bar | Sample content. Document content is read-only |
| Board and Notes | Add, move and filter cards. Edit itinerary and packing entries, check off items. Changes last for the desktop session |
| Calendar and Meetings | Inspect and add entries to a shared sample schedule. No invitations or provider sync |
| For you and GitHub | Inbox links to chats and an expandable sample review queue. No GitHub account connection |
| Drive | Integration resumed 28 December. The server has it, and [`aulora-drive`](../../rust/crates/drive/README.md) is what all native apps share of it. The desktop's screens are being written. Not in 2.0: folders, and pictures and PDFs without a connection |
| [iOS](../../rust/apps/mobile-ios/README.md) and [Android](../../rust/apps/mobile-android/README.md) | Offline previews with ten conversations, quoted replies, system themes, search with navigation among matching messages, copying and editing local sends. Each device caches drafts, pending quotes, recent sends and the selected chat. Android is still a spike |
| Web | Not started |

**On the server side:**

| Part | Where | State |
| --- | --- | --- |
| Message server and sync | `rust/server`, `rust/crates/sync` | Merged. Speed measured on Linux only |
| Import from 1.9.1 | `rust/import`, `rust/m0c` | Merged. Tested on made-up data only |
| File history, and engines that read and edit Word, Excel, PowerPoint, PDF, images and text | `rust/files` | The history and the engines are in the server (`rust/backend/src/files`). No app is connected to them yet. No result has been opened in Microsoft Office yet |
| Drive sync, and an adapter for Google Drive | `rust/files/sync` | In the server, without accounts until the connections package. Tested only against fakes, never Google |

## Drive and Microsoft

**Owner decision, 28 December 2026.** Work resumes, as part of finishing every
milestone through M10. See [the execution plan](execution.md). The pause below is history,
and its notes on picking the work up again still apply.

**Owner decision, 24 December 2026.** Drive and Microsoft integration is paused.
It isn't cancelled. The merged code stays, and its tests still run in CI when
`rust/files` changes.

The pause covers:

- **Google Drive:** sync, the file picker, and editing Google Docs, Sheets and
  Slides. That's the rest of M0d, all of M0f and M0g, and the Drive rows of M4.
- **Microsoft Office:** editing Word, Excel and PowerPoint files, and checking the
  results in Microsoft Office.
- **Connecting `rust/files` to the server.** Nearly all of it serves the two above.
  Encrypted chat attachments are separate work, in M3.

Google Calendar and GitHub are not paused. The PDF work is finished as far as it
goes, and waits with the rest of `rust/files`.

### Picking it up again

1. **Drive sync, slice 3b:** bring back Drive versions that an Aulora save
   replaced. Built and tested against the fake Drive in
   [#164](https://github.com/chark1es/Aulora/pull/164). It continues the paused
   branch, whose [handover note][slice-3b] records where it stood.
2. **Drive sync, slice 4:** the conflicted copy, resolving conflicts, notices,
   access changes, disconnecting, and reviewing a stopped link. Built and tested
   against the fake Drive in [#182](https://github.com/chark1es/Aulora/pull/182).
3. **Integration:** move `rust/files` into the server with routes, licences and
   CI. Make the four [harness fixes](../../rust/BACKLOG.md#checkpoint-b-harness-problems)
   in the same change, then record the M0b benchmark once.
4. **Against the real services:** the picker, live tests of the
   [Google adapter](../../rust/files/sync/google/README.md#owed-live), and Office
   files opened in Microsoft Office. These need the accounts and the
   computer listed below.

**Don't connect sync to anyone's real files before slice 4 and a live test.** Known
gaps are in
[the backlog](../../rust/BACKLOG.md#drive-sync-m0d-slices-3a-3b-and-4) and in
[the sync README](../../rust/files/sync/README.md).

## What to do next

**Owner decision, 24 December 2026.** Work on the real app may start before M0 is
finished, the same way M0d was allowed to start early. Checkpoint B stays open, and
nothing counts as passed until it is.

The risk is that the desktop renderer or message speed turns out too slow on real
computers after more has been built on them. Running Checkpoint B early limits that
risk.

This work can proceed without Drive or Microsoft:

1. **Finish the desktop shell (M1).** Exercise long lists on each OS. Automated checks cover the horizontal split layouts through four panes, including compact mode.
   Check window placement and tab dragging across physical
   displays, mixed-direction selections, emoji, native input methods and
   screen-reader announcements on each platform. The current caret model infers
   direction from shaped glyph positions and divides ligatures evenly.
2. **Accounts and server (M2).** Sign-in, two-factor, password reset, email
   verification, permissions, encryption keys, and the move off Convex.
3. **Chat (M3).** Channels, direct messages, threads, reactions, attachments,
   search, people and notifications.

## Needed from the owner

| What | What it's for | Needed now? |
| --- | --- | --- |
| Mac, Windows and Linux desktops, and a server on the same wired network | Checkpoint B. Follow [the session runner](../../rust/checkpoint_b/README.md) | Yes, the sooner the better |
| Screen-reader and text-input checks on those computers | Evidence still owed from the first desktop tests (M0a) | Same day as Checkpoint B |
| Answers to the [open product questions](feature-audit.md#open-questions-for-the-product-owner) | Each one before the feature it affects | As they come up |
| A choice about Drive's 200 protected versions per file. Keeping replaced versions uses them up for good: [6 a day on a busy test file](../../rust/files/sync/README.md#what-a-busy-file-costs-in-pins), so it runs out in 16 to 30 such days | Drive sync, slice 3b | Before real files are linked |
| A Google test project with two test accounts | Live Drive sync and the picker | No, paused |
| A Windows computer with Microsoft Office | Checking edited Office files | No, paused |

## Everything left, by milestone

| Milestone | Left to do |
| --- | --- |
| M0 · Prove the risky parts | Checkpoint B on real computers. The two-device call test (M0e), which waits for Checkpoint B. Paused: the rest of M0d, M0f and M0g. Then the owner's sign-off |
| M1 · Desktop shell and import | Platform checks for themes, tabs, splits, cross-window dragging and multiple displays, accessibility on all three systems, importing real data |
| M2 · Accounts, sync and migration | Sign-in and recovery, permissions, keys, the 1.x bridge, clean installs, upgrades and rollback |
| M3 · Chat and meetings | Channels, messages, threads, files, search, notifications, calls, screen sharing, meetings, transcripts |
| M4 · Work screens | Persist and sync boards and notes, connect GitHub and Google Calendar, add image, text and code viewers. Paused: Drive, Google editors, Office |
| M5 · Administration and rehearsal | Workspace and server admin, licensing, bots and webhooks, installers, backups, a full rehearsal |
| M6 · iOS | Validate UIKit on Apple hardware, add live data and the remaining screens and services |
| M7, M8 · Android | Complete the two-device trial, including RecyclerView, TalkBack, lifecycle and audio, before committing to the full app |
| M9 · Web and guests | The web app and guest calls |
| M10 · Release 2.0 | Final bridge release, distribution, cutover |

**Google Calendar** starts with reading and single events, as the architecture says. Not planned for
a milestone yet: answering invitations, changing a series or one of its times, and calendars that
share only when someone is busy.

[The plan](architecture.md#milestones-through-release) has the details and the
conditions for each one. Its week ranges are for one person.

## Carry on from another machine

**Set up**

1. Clone with full history. The benchmark checks need it.
2. Install rustup (it picks the pinned Rust version by itself), Docker, and Python
   3.12 or newer, 3.13 on Windows. On Linux also install the packages in
   [the Rust README](../../rust/README.md).
3. Start the app from `rust/` with `cargo run --locked -p aulora-desktop`. It opens
   on sample data and needs no server.
4. `rust/files` is a workspace of its own. Its tests need Postgres and MinIO. Start
   them as [its workflow](../../.github/workflows/rust-files.yml) does.

**Know before changing code**

- **The benchmark goes stale.** Any change under `rust/apps`, `rust/crates`,
  `rust/server`, `rust/m0b`, `rust/licenses`, `rust/.cargo`, or to the root Rust
  manifests and toolchain file, outdates the recorded M0b series. CI's desktop job
  then fails its strict check until a new one is recorded. Finish all the changes
  first, then record once, on a quiet computer, with
  [the series script](../../rust/m0b/series.sh).
- **Use merge commits,** never squash. The benchmark's records point at commits.
- **The required check isn't enough.** It doesn't cover `files`, `identity` or the
  three desktop builds. Check those by hand before merging.
- **The design is frozen** at
  [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html). Changes to it are
  logged in [the design audit](../../mockups/rust-app/DESIGN-AUDIT.md).
- **Smaller problems** are in [the backlog](../../rust/BACKLOG.md).

**How the work has been done**

- One lead delegates, reviews, decides and merges. Claude Opus 5.6 at high effort
  implements.
- After interface work, Claude Opus 5.5 at high effort audits the design. The
  implementer applies its findings.
- When a pull request is complete, three models review it once: DeepSeek V4.1
  Flash, GPT 6.3 Astra (high) and Claude Opus 5.5 (high). One round of fixes and one
  short re-check follow. After that, only blockers are fixed.
- Astra's provider has stopped several of its reviews as a possible security risk,
  even with a brief about correctness only. Say so in the pull request when it
  happens.
- Implement everything, then build and test once. Run one heavy job at a time.

**What reviews kept finding**

- An answer that is missing or uncertain means refuse and record. It's never proof.
- Fakes and test judges were kinder than the real thing. Most serious bugs hid there.
- One worker passing says little. Test two at once.
- A test counts only once it has been seen failing without the fix.
- Try parsers on a large set of real public files, not just on fixtures.

**Not in Git**

The lead's private notes, review scripts and public sample files stayed on the old
machine. Every bug they found has a test in the repository, so nothing here depends
on them. Accounts, keys and the address of the owner's Linux test server aren't
written down. Ask the owner.

[slice-3b]: https://github.com/chark1es/Aulora/blob/4eaea940515d713345b8156e37c27d67d6720dbe/rust/files/sync/SLICE-3B.md
