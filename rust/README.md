# Aulora Rust rebuild

Run commands in `rust/`. Rustup selects Rust 1.100.0. The desktop uses
[GPUI](https://docs.rs/gpui/0.3.0/gpui/) and
[gpui_platform](https://docs.rs/gpui_platform/0.3.0/gpui_platform/) 0.3.0.
The binary selects the platform. The UI crate also runs in a GPUI test window.

For Linux use a working Vulkan or EGL driver and a Wayland or X11 session.
On Debian 13 install the development packages with

```sh
sudo apt-get install build-essential pkg-config libfontconfig-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libwayland-dev
```

```sh
cargo run --locked -p aulora-desktop
cargo fmt --all --check
cargo build --workspace --all-targets --locked
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
cargo install --locked cargo-deny --version 0.22.3
cargo deny check licenses
cargo xtask license-drift
cargo xtask test-only
```

## Native client previews

See the [desktop workspace](../mockups/rust-app/shots/gpui-workspace.png),
[Launch board](../mockups/rust-app/shots/gpui-launch-board.png) and
[restored Android reply](../mockups/rust-app/shots/android-pending-reply.png).

Run `cargo client-test` from this directory for the fast edit loop. It tests
nine small crates for chat, boards, notes, scheduling, tokens, workspace layout,
text layout, preferences and Android bridge generation. They use `target/quick` and need only two
Unicode libraries, so they can run independently of GPUI.
Run `cargo test --locked -p aulora-ui-gpui` for desktop behavior.
Use `--timings` on a build to see which dependencies take time.

- **Desktop** starts in dark mode on first launch. Choose `light`, `dark` or
  `match system` from the account menu or Jump. The preview saves this choice
  in its own [config directory](EMBER-LOAM.md#light-theme).
  Use **Move tab to new window** in Jump or Mod+Shift+N (Cmd on Mac,
  Ctrl elsewhere) to detach the active tab into a separate offline window.
  The command is available when the current server has at least two tabs.
  Drag a tab onto a tab strip or pane edge in another offline window on
  the same server. **Move tab to next window** in Jump also works without
  a mouse. Window placement and drag targeting depend on the platform.
  On macOS keep both windows on the same display. On Wayland the destination
  is inferred from pointer entry immediately after release. When overlapping
  windows have no known stacking order, use Jump.
  Up to eight windows share themes, committed drafts and locally sent
  messages per server. Each has its own focus, history and scroll positions.
  Moving a tab to another window carries its reply target, unfinished message
  edits, unfinished cards, new note entries and calendar or meeting form in memory.
  **Quit Aulora** in Jump reopens all remaining windows on the next launch.
  Closing an individual window removes it from that set. Closing the last
  window saves it. Windows reopen at their last normal size and position,
  adjusted to fit the available display. Wayland chooses its own positions.
  It remembers the selected server and pane, directory visibility, the
  last 16 destinations in each direction per chat tab and the top message
  in Design when available. A window with over 64 tabs resets to the default.
  Use Mod+Shift+F to search the offline workspace. Choose a result with the
  arrow keys and Enter to go to a chat, roadmap passage, card, note, review
  request, meeting or calendar entry. A search that would change the day of
  a calendar draft opens another tab. Mod+F opens Find in a conversation
  or the roadmap. Enter advances one message or document block and Shift+Enter
  goes back. F3 and Shift+F3 work outside the field (Cmd+G and Cmd+Shift+G on
  Mac). Escape closes Find.
  Left and Right follow glyphs on screen. Shift+Arrow selects one grapheme at
  a time and keeps the selection contiguous in text order. In mixed-direction
  text it can stop where the reading direction changes. Use Shift+click to
  choose a farther endpoint. Home, End and deletion follow text order.
  In offline mode, open a sample channel or direct message, type a message and
  press Enter or Send. Hover or tab to a message to reply or copy it.
  Choose the pencil on a message you sent locally. You can change the
  quote separately or clear it to remove it. Enter saves and Escape
  cancels while you're editing. Either way, focus returns to the edited row
  in Design or the message list in other chats. Your draft and pending reply
  stay in the composer. Saving updates the message across windows on the same server.
  If another window changed it first, copy your edit before cancelling
  and reopening the message.
  Reply shows a preview above the draft. Cancel keeps the text. Sending
  adds the quote. In the short conversations, Shift+Tab from the composer
  reaches the last visible message’s actions. Use Up, Down, Page Up,
  Page Down, Home and End to scroll. In Design you can also toggle an
  existing reaction, expand replies or open the sample guide.
  Use the server name to switch workspaces. Other servers’ badges appear
  in the menu and the optional server list.
- **Offline work screens** share changes across windows on the same server.
  Add, move and filter cards on the Launch board. In Notes, edit the trip
  itinerary and check off packing items. Calendar and Meetings share one
  schedule, with June 24, 2026 as the sample day. Select a day or add an
  entry. Meetings has a filter and a Past toggle. No invitations are sent.
  For you opens the relevant chat or review queue. GitHub shows two sample
  review requests with expandable details. The field guide is an illustrated
  sample, not a PDF viewer. These screens have no external accounts or sync.
  Desktop drafts, local messages and work screen edits disappear on quit.
- **[iOS simulator](apps/mobile-ios/README.md)** uses UIKit and Rust. Run
  `apps/mobile-ios/simulator.sh` on an Apple silicon Mac with Xcode.
- **[Android experiment](apps/mobile-android/README.md)** uses Android Views
  with generated Java and JNI bindings. On Linux with the SDK and NDK, run
  `apps/mobile-android/build.sh arm64-v8a`, or `x86_64` for an emulator.

Both phone apps follow the system theme. Search filters the directory as you
type. A matching draft takes priority. Otherwise the row previews the newest
message matching the text or sender. Tap to scroll to that message and
highlight it. When several messages match, use the arrows to step through
them. Title-only matches open at the latest message. On Android, long-press
to copy a message or tap Edit beside a local send. On iOS, touch and hold
for Copy and, on a local send, Edit. Saving an edit updates the matches on
iOS and ends highlighting on Android. Go back to see updated search results.
Tap a message to reply. Each conversation keeps its pending quote until
you send or cancel it. Cancel keeps your text. You can edit messages you
sent on this device. Quotes already copied into replies keep the wording
they had when you started the reply. When backgrounded, the
previews save drafts, pending quotes, the selected chat and recent local
messages in app-private storage. They discard the search text. The app can
read both earlier cache versions. Older builds cannot read this new format.
Use sample text only. The app does not encrypt this cache.
Neither preview connects to a server or replaces an installed
1.x client. Their shared [chat state](crates/chat/src/lib.rs) has no platform
dependencies. Desktop uses the same sample messages and local history.

## Private Design stream · M0b

The shell starts offline by default. Leave `M0B_ORIGIN`
unset for every M0a run. The [server runbook](server/README.md) covers
the opt-in synthetic composer, Linux harness, D11 and six-direction
reference procedure. The [Linux diagnostics](evidence/m0b/README.md)
use two Xvfb screens and cover both directions.
The [Checkpoint B session runner](checkpoint_b/README.md) automates the six-direction runs.

In live Design, duplicate tabs on a server share unread messages and the
New divider. Each tab keeps its own scroll position. The control above the
composer counts unread messages and goes to the oldest one, pointing up or
down to it. Reading them clears the count in every view. While a manual mark
holds, it walks down the unread run a view at a time and then offers the way
back to its start. The divider stays until the last visible view leaves
Design or another unread run begins. Sending or retrying reveals the queued
message. Confirmed messages follow server order ahead of the local queue.
Reconnecting preserves the anchored message when it is still available.
If the server has dropped it, reading resumes at the first available row.

**Mark unread** is in a live Design message's **More actions** menu, and
Alt+click (Option+click on macOS) on a message does it directly. That message
and every later one from other people become unread, with the New line above
it. They stay unread while on screen until you leave the conversation and
return, press Esc or post, or none of them is still loaded. Your own messages can't be marked. Read state is
kept in memory only, so quitting forgets it.

## Identity-100 migration · M0c

The [restore runbook](m0c/README.md) covers a disposable v1.9.1 snapshot,
resumable Postgres import and policy comparisons. The [local diagnostic](evidence/m0c/README.md)
includes the fixture, source and target digests, and checkpoint logs.

## Controls and scope

The [01g comparison and coverage notes](EMBER-LOAM.md) track the frozen design,
the native test cases and the remaining platform work. The shell starts on
Ridgeline Studio with a 1,000-message Chat view and the read-only Q3 roadmap.

- Use the title-bar switcher to change servers. Open Eli Rowan's account menu
  and choose **Show server list** to toggle the optional column. The feature
  rail stays visible. Channels and direct messages belong to a Chat tab.
- Tab and Shift+Tab traverse controls. Enter or Space activates an actionable
  button. In live Design, a message's More actions button opens its menu,
  which also opens with Down or Up. F6 and Shift+F6 cycle panes. On macOS, Cmd+Option+Left/Right moves
  to the adjacent pane. Mod below means Cmd on macOS and Ctrl elsewhere.
- Mod+K opens Jump and Mod+T opens New tab. Type to narrow the list, use
  Up/Down, Enter to open or Escape to return. Shift+Enter targets the other
  pane. Ctrl+Tab and Ctrl+Shift+Tab cycle logical tabs. The same commands
  appear for a matching Jump query, including `tab`.
- Drop before a tab or on the plus target to append. Drop on a pane edge
  to split. On a tab or its close button use Alt+Shift+Left/Right to reorder
  or Alt+Shift+Up/Down to split before or after the pane. The
  [workspace](crates/workspace/src/lib.rs) allows four leaves. Mod+W closes
  a tab. Closing a pane's last tab removes that split. Closing the last
  tab in the window leaves an empty pane with an open button.
- When the panes no longer fit side by side, **All tabs** lists the hidden
  panes below the current tabs. Choose a tab to switch panes. Widen the
  window to bring back the split.
- Mod+Shift+T or **Reopen closed tab** in Jump restores up to ten tabs per
  server during this session. Each returns to its original position or the
  focused pane if its pane closed. It keeps its navigation history, directory
  visibility and current conversation draft. Offline chat also keeps the
  scroll position unless the view was following the latest message.
- Drag a divider or focus it and use Left/Right for 16 px steps and Home/End
  for the limits. The directory docks when Chat has 224 px for it and at
  least 520 px left for the conversation. Use Toggle conversations to open
  an overlay below that width. Activate Channels or Direct messages to
  collapse or restore that group in the current tab.
- Wheel over either pane. Use Up/Down on messages and Up/Down or Page Up/Down
  on the seeded paper. Local text drafts follow a conversation within a
  server for this session. In the offline sample, calls, unread counts,
  sharing and document editing are synthetic fixtures.

**Owner decision · 17 December 2026.** The owner waived Checkpoint A
(“Skip that step”) and authorized M0b to start now. M0a reference-hardware
timing, screen-reader and IME evidence remains due at a later checkpoint.
Keep the qualification tooling and inputs available. GPUI performance on
reference hardware remains an open risk.

## Qualification status

**M0a qualification remains open.** No reference desktop, native reader or platform
IME pass has been recorded. The committed D10 baseline is verified separately
from each build. The native runs still need a clean checkout of the exact
port revision and its own build manifest. Cross-checking Rust types cannot
establish what a compositor presented or what a reader spoke.

### Threat model

Qualification assumes an honest operator following the runbook on their own
hardware. The importers and reducer check record format, completeness and
consistency. Retained evidence is editable text and the build manifest is
unsigned. Deliberate evidence editing, including padding a run with plausible
render samples and rewriting its summary, is outside this threat model.

### Diagnostic evidence only

The [GPUI tests](evidence/m0a/gpui.txt) exercise the synthetic focus, reader
and input protocols. [D11 results](evidence/m0a/licenses.txt) cover the lock,
inventory and assets. The headless GPUI captures show the
[initial layout](../mockups/rust-app/shots/gpui-01g-initial.png),
[server switcher](../mockups/rust-app/shots/gpui-01g-switcher.png) and
[server column](../mockups/rust-app/shots/gpui-01g-server-list.png).

WSLg diagnostics use Debian 13 under WSLg 1.0.79, Weston Wayland at 60 Hz,
1440 × 900 logical pixels at 1× and Mesa 25.0.7-2+deb13u1 llvmpipe (LLVM
19.1.7). Clock 4 is CLOCK_MONOTONIC_RAW. Weston reported a period of
16,666,666 ns and zero sequence numbers. These results measure Weston,
with no physical scanout evidence.

The historical [anchored rerun](evidence/m0a/wslg-anchored/trace.txt) starts
at slot zero, recovers six empty slots around the
[calibration pause](evidence/m0a/wslg-anchored/cal.txt) and records **7,089
misses in 18,000 slots** with render p95 13.373757 ms. All 603 live focus
observations matched. The requested 16 ms steps took 16.230–85.281 ms.
Compilation and tests overlapped the trace. All presentation flags were zero.
These software estimates cannot qualify the desktop. The current reducer
rejects both anchored CSVs during the refresh drift and phase check, even
in diagnostic mode.

The [WSLg v2 check](evidence/m0a/wslg-v2-check.txt)
stopped at `capture-error,wp_presentation v2 required` and the reducer
returned failure. This session offers v1, so no new frame timings or flags
were available. The GPUI integration replay matched all 603 observations.
Its 200 scheduled 16 ms steps took 16.153–17.436 ms. Native input delivery
remains unverified.

The earlier 2026-12-16 [submission-hook diagnostic](evidence/m0a/wslg-submission.csv)
recorded 15,860 app frames, render p95 7.528606 ms, 2,141/18,000 misses,
a longest gap of 8 and 150 gaps of at least two. Peak RSS was 204,128 KiB.
The [calibration](evidence/m0a/wslg-calibration.csv) joined 559 frames and
spanned six empty slots between IDs 119 and 120 (116.177 ms). Both CSVs
retain the old startup indices and replay only as archived diagnostics. Compilation and tests overlapped this diagnostic.
The executable preceded the final close-button hit-test and missing-hook
error handling fixes. Its SHA-256 was
`1b5786a6b81b832625bae9d81948f1a62b77949b476d80d8d61340fc82096860`.

Earlier four-column traces lack submission times and refresh metadata.
The [previous run](evidence/m0a/wslg.csv) recorded 16,465 frames, p95
6.869 ms, 1,537 misses and a longest gap of four. The
[development run](evidence/m0a/wslg-development.csv) overlapped compilation
and recorded 8,354 frames, p95 5.242 ms and 9,647 misses. Use the reducer
with `--diagnostic 60 0.01` to verify their archived indices. Legacy mode
cannot qualify a run.

## Reference-hardware qualification runbook

Run from `rust/` on **each** physical desktop. Use only the synthetic fixtures.
Follow the [M0a protocol](../docs/rust-redesign/architecture.md#m0-work-packages)
and [evidence requirements](../docs/rust-redesign/architecture.md#reproducible-evidence).

### 1. Freeze the inputs before measuring

1. Use a clean checkout with the full Git history. The [D10 freeze](evidence/m0a/baseline.txt)
   at `0bd1208d` covers only the mapping and the 19 week cells, including both
   M9 alternatives. Keep that record unchanged. Before every run and at
   Checkpoint A verify both D10 and the separate [qualification inputs](evidence/m0a/inputs.txt).
   On Windows use python for python3.

   ```sh
   python3 baseline.py --verify
   python3 qualification_inputs.py --verify
   ```

   The [generator](crates/ui-gpui/src/chat.rs) uses seed `0xA0102026`, 996
   history rows and four fixed messages. The inputs record pins the generator,
   fixtures, IME corpus, replay, instrumentation, reducer and Python scripts.
   The reviewed list is `INPUTS` in [qualification_inputs.py](qualification_inputs.py).
   Re-pin when a listed file changes or when adding, renaming or removing a
   qualification input. Update the list in the same change. An unrelated
   helper outside the list requires no re-pin.
   To establish an approved pin before qualification, commit the inputs first,
   then run `python3 qualification_inputs.py --draft > evidence/m0a/inputs.txt`
   and commit that record separately. The verifier checks each SHA-256 and
   requires byte identity with the recorded ancestor and a committed record.
   A later build can therefore include the record itself. Keep the actual
   build revision in `build.json` and the inputs revision in each run's
   `commit.txt`. Build, record, capture and native focus replay check the
   inputs. Record and both capture paths reject a missing or different run pin.

   After committing the pin, run
   `cargo test --locked --workspace --all-targets -- --nocapture` and refresh
   [gpui.txt](evidence/m0a/gpui.txt) from the results. Record the full
   `git rev-parse HEAD` as `Build commit` and the pin as `Inputs commit`.
   The command-line `--verify` checks the GPUI report at HEAD and requires
   an identical working copy. The report goes stale if the input pin changes
   or if the Cargo configuration, toolchain, lockfile, apps, crates or license
   workspace differ from the build. This includes untracked files unless Git
   ignores them. Evidence-only commits leave the report current. Re-run the
   GPUI checks after a shell change even when it does not require a new pin.
2. Use one primary display, fixed **60 Hz**, default text size, no adaptive
   refresh. Use an external display if necessary. Verify **1440 × 900 logical points at scale 2**
   on macOS and 1440 × 900 logical pixels at scale 1 on Windows and Linux.
   Keep the app foreground, unobscured, at its initial size with both panes.
3. In each run directory created in section 3 record
   OS/build, CPU, GPU and driver, display, clock, refresh, scale, compositor,
   tool versions, seed, fixture hash, commit, executable hash, resident memory
   and deviations per run. Record reader profiles and allowed speech variants
   before testing. Keep raw stderr, profiler captures, addresses and any
   machine-specific paths outside Git. Review sanitized evidence before adding it.

### 2. Install the native tools

- **macOS** — Install Xcode including Metal tools and select it with
  `sudo xcode-select -s /Applications/Xcode.app/Contents/Developer`. Verify
  `xcrun -f metal` and `xcrun -f metallib`. Use Instruments, Accessibility
  Inspector and built-in VoiceOver. Add Japanese Romaji, Simplified and
  Traditional Chinese Pinyin and Korean 2-Set input sources.
- **Windows** — Use x64 MSVC Build Tools with Desktop development with C++
  and Windows SDK. Install NVDA, Accessibility Insights for Windows,
  PresentMon and Windows Performance Toolkit. Add Microsoft Japanese IME,
  Chinese Pinyin and Traditional Chinese input and Microsoft Korean IME.
  Use elevated Git Bash for the byte-oriented capture commands below.
- **Native Linux** — Use GNOME on Wayland (Mutter), hardware Vulkan,
  `wp_presentation` v2 and an active AT-SPI bus. On Debian 13 install the build
  dependencies above and run

  ```sh
  sudo apt-get install python3 wayland-utils vulkan-tools fonts-noto-cjk orca accerciser fcitx5 fcitx5-config-qt fcitx5-mozc fcitx5-chinese-addons fcitx5-hangul
  # Alternative IBus session for comparison
  sudo apt-get install ibus ibus-mozc ibus-libpinyin ibus-hangul
  echo "$XDG_SESSION_TYPE"
  wayland-info | grep wp_presentation
  vulkaninfo --summary
  ```

  Activate **one** framework per login, configure Mozc, Pinyin with both
  Chinese scripts and Hangul, then log in again. Verify preedit in the
  composer. Use fcitx5 with Mozc for the required Japanese replay. Enable
  screen reading for the reader case and launch Orca and Accerciser.
  Reject X11, XWayland, WSLg and software rendering for qualification.

Install rustup, Python 3.12+ (3.12.4+ on Windows) and cargo-deny 0.22.3. Install Noto CJK
fonts where needed and confirm the corpus displays without missing glyphs.

### 3. Build and prepare the run

Use Bash on macOS and Linux or elevated Git Bash on Windows. On Windows put
[PresentMon-2.4.1-x64.exe](https://github.com/GameTechDev/PresentMon/releases/tag/v2.4.1)
on PATH. Run the workspace checks above first.

```sh
set -euo pipefail
case "$(uname -s)" in
  Darwin) os=macos; py=python3; ext= ;;
  Linux) os=linux-wayland; py=python3; ext= ;;
  MINGW*|MSYS*) os=windows; py=python; ext=.exe ;;
  *) exit 1 ;;
esac
cargo build --locked -p aulora-ui-gpui --examples
"$py" -B -m unittest test_qualification
mkdir -p "evidence/m0a/$os"
manifest="evidence/m0a/$os/build-$(git rev-parse HEAD).json"
"$py" qualify.py --manifest "$manifest"
target_dir=$(cargo metadata --no-deps --format-version=1 --locked |
  "$py" -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
app="$target_dir/qualification/aulora-desktop$ext"
reduce=target/debug/examples/summarize$ext
```

[qualify.py](qualify.py) verifies the SHA-256 of each instrumentation
`.crate` in Cargo's registry cache against [Cargo.lock](Cargo.lock). It
extracts those bytes into staging under `target/qualification/`. It pins
the pristine and patched tree digests (sorted relative UTF-8 names, NUL and
binary SHA-256 per file in package order) and unified patch digest for each
renderer, including the separate Apple cross-check. Stop on missing archives
or changed hashes. Run `cargo fetch --locked` to populate an empty cache.

The script publishes the complete tree by atomic rename to
`target/qualification/<renderer>-<patched-sha256>/`. Cargo's command-local
path override points to the renderer package inside that directory. On
macOS the same tree includes the sibling `gpui/` shader input. A matching
tree is verified and reused. A mismatch stops the build. The script never
changes a published tree or automatically removes one, so a compiler that
outlives Python can continue reading the same files.

`qualify.py` requires Python 3.12 or newer for junction detection. Windows
requires 3.12.4 or newer so private launch directories honor mode `0700`.
The script refuses symlinks and junctions at the Cargo target directory
or its `qualification/` child before cleanup. If your target directory is linked, set
`CARGO_TARGET_DIR` to its real path. Python holds a non-inherited lock
through cleanup, staging, publication, Cargo and the final writes.
`--record` and `--capture` hold the same lock through verification and
execution. A concurrent qualification command, including `--prune`, exits
if the lock is busy.

Each native release qualification is a full rebuild. While holding the lock,
the script creates a unique empty directory under `target/qualification/`
for both Cargo outputs and intermediate files. Cargo must report exactly one
`aulora-desktop` binary inside it, including any configured target triple.
The script copies the executable, compares both SHA-256 hashes and removes
the isolated directory. The next locked run sweeps leftovers from interrupted builds.

Every qualification command uses rustup to resolve Cargo and rustc and
checks both releases against [rust-toolchain.toml](rust-toolchain.toml).
The script invokes Cargo by absolute path, sets `RUSTUP_TOOLCHAIN` to the
pin and clears `__CARGO_*` and `RUSTC_BOOTSTRAP` from the child environment.

For native releases, the script passes the absolute rustc path to Cargo.
It clears compiler overrides, disables compiler wrappers and forces debug
assertions off for the release profile and wildcard package override. A named
package override can still take precedence, so every Cargo artifact must report
`debug_assertions=false`. The native build and `--record` also query the
copy with `--build-info` and require exactly `build,debug_assertions=0`.
The desktop reports 1 if either the executable or the GPUI capture crate
has assertions enabled.

**Run `"$py" qualify.py --prune` only when no build or recording is in
progress and all surviving compilers have finished.** The lock cannot
detect readers. Pruning keeps the trees pinned by this checkout and the
one in `target/qualification/build.json`. Add `--manifest "$manifest"` to
also keep the tree from a separate owner manifest. Other published versions
are deleted only if their contents match their names. Symlinks and
unverified directories are left alone. Under the same idle conditions,
you can manually remove legacy fixed directories (`gpui`,
`gpui_platform_apple`, `gpui_renderer_d3d11` and
`gpui_renderer_wgpu`), `.build-pgid` and old `tmpXXXXXXXX` or
`gpui*.tmpXXXXXXXX.old` leftovers. Rebuild before recording with the new layout.

Build once before the three runs. The native release build requires a
clean Rust source tree (excluding evidence) and creates a new manifest
outside `target/`. It binds the Git commit ID, Cargo and rustc version lines,
executable SHA-256, pristine and patch digests, full `patched_sha256` and
`renderer_path` relative to `target/qualification/`. Have the owner retain a
separate read-only copy immediately after building. Use a fresh manifest
name for any rebuild and retain the old one. Keep HEAD fixed until all three runs have finished.

Each `--record` and `--capture` repeats verification, extraction and patching
in a fresh directory. Both reject a missing or changed published tree
without republishing it. They compare the saved executable hash, source
digests, Cargo and rustc versions and current commit with both the local
record and the retained manifest. Each launch copies the executable into a
fresh private directory, checks that copy against the expected hash, runs it
and removes the directory.
If cleanup fails, the script warns and retries on the next locked run.
This assumes no other process locates and modifies the private copy during launch.

Compare each run's `build.json` to the owner's copy before acceptance.
The separate manifest detects replacement of the executable and local
record together. It is unsigned. Someone able to replace the owner's copy
too can defeat this check.

For each desktop repeat the run setup below and sections 4–5 with `n=1`, `n=2`, then `n=3`.
Start each run in a new directory. Keep raw captures in ignored target storage.

```sh
n=1
run=evidence/m0a/$os/run-$n
raw=target/$os-$n
mkdir "$run" "$raw"
"$py" baseline.py --verify
"$py" qualification_inputs.py --verify | tr -d '\r' > "$run/commit.txt"
"$py" qualify.py --manifest "$manifest" --record "$run"
cmp "$manifest" "$run/build.json"
cp crates/ui-gpui/fixtures/messages.sha256 "$run/"
```

Use a single window and surface generation. Do not resize the OS window,
change displays or cover the app. The warm-up drives the renderer for three
seconds. Capture continues two seconds beyond the requested duration and
drains callbacks for one second. The window closes automatically.

### 4. Calibrate, then measure

Time synchronization matters for capture only on Linux, where it can slew
`CLOCK_MONOTONIC` during a run. Before each capture, especially after boot
or resume, let synchronization settle. With chrony run
[`chronyc waitsync 60 0.001 10`](https://chrony-project.org/doc/4.6/chronyc.html#waitsync)
and then [`chronyc tracking`](https://chrony-project.org/doc/4.6/chronyc.html#tracking).
Run `chronyc tracking` again **immediately after each capture**, including
the separate Wayland debug calibration. Save both readings in the evidence.
Check all three fields manually before starting and again after capture.
Require a successful wait, absolute `System time` (remaining correction)
≤ 1 ms, `Skew` ≤ 10 ppm and absolute `Frequency` ≤ 100 ppm (fast or slow).
If any reading is missing or exceeds its limit, let synchronization settle
and repeat the run. `qualify.py` does not enforce these thresholds.

`waitsync` checks the remaining correction and the estimated frequency error
bound (`Skew`). The frequency correction itself contributes to drift against
the raw clock. The 100 ppm limit leaves room within the clock 4 tail allowance
of 500 ppm. With another Linux time service, check the equivalent values.
A large slew can exceed that allowance or the clock 1 refresh drift limit.
Chrony's [default maximum slew rate](https://chrony-project.org/doc/4.6/chrony.conf.html#maxslewrate)
is about 83,333 ppm.

The following checks are optional because time synchronization does not slew
[QPC](https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps)
or [`CACurrentMediaTime`](https://developer.apple.com/documentation/quartzcore/cacurrentmediatime%28%29).
On Windows check [`w32tm /query /status`](https://learn.microsoft.com/en-us/windows-server/networking/windows-time-service/windows-time-service-tools-and-settings)
in Command Prompt for a recent successful sync. On macOS check
[automatic date and time](https://support.apple.com/guide/mac-help/set-the-date-and-time-automatically-mchlp2996/mac)
in System Settings → General → Date & Time.

First run the platform block and the common reduction with `mode=calibrate`.
Review the calibration before repeating **both** blocks with `mode=trace`.
Keep inputs idle and record resident memory with Activity Monitor, Performance
Monitor or ps. The shell scrolls 1,000 rows every ten seconds and oscillates
the divider every six seconds.

```sh
mode=calibrate
# After a valid calibration, set mode=trace and repeat the same commands.
```

#### macOS and native Linux

On Linux with chrony, keep just the three fields below to avoid recording
time server identities. With another service, substitute equivalent checks.

```sh
record_tracking() {
  LC_ALL=C chronyc tracking | grep -E '^(System time|Frequency|Skew) +:' | tee "$run/$1-clock-$2.txt"
}
if [ "$os" = linux-wayland ]; then
  chronyc waitsync 60 0.001 10
  record_tracking "$mode" before
fi
# Check the limits before continuing.
"$py" qualify.py --manifest "$manifest" --run "$run" --capture "$mode" 2>"$raw/$mode.log"
if [ "$os" = linux-wayland ]; then record_tracking "$mode" after; fi
grep -E '^(viewport |wp_presentation version |presentation clock )' "$raw/$mode.log" > "$run/$mode-display.txt"
```

- On macOS 12+ compare each drawable's presentedTime to Instruments Metal
  System Trace. The [Metal hook](crates/ui-gpui/src/trace/macos.rs) uses
  CACurrentMediaTime and the window's NSScreen. Reject zero or variable
  refresh intervals. A zero presentation time is a discard.
- On Wayland run the following separate debug calibration once per run.
  Verify that every [feedback request](crates/ui-gpui/src/trace/presentation.rs)
  precedes the corresponding buffer commit on the same surface. Record the
  output ID, advertised clock, period, sequence and discards. The flags column
  is a bit mask with vsync 1, hw_clock 2, hw_completion 4 and zero_copy 8.
  The hook binds exactly v2. It emits `capture-error` on v1, a missing or
  changed output, or a displayed frame missing vsync, hw_clock or
  hw_completion. A reported period alone cannot rule out adaptive refresh.
  Keep raw protocol logs local.

```sh
chronyc waitsync 60 0.001 10
record_tracking wayland-debug before
# Check the limits before continuing.
WAYLAND_DEBUG=client "$py" qualify.py --manifest "$manifest" --run "$run" --capture calibrate 2>"$raw/wayland-debug.log"
record_tracking wayland-debug after
grep -E 'wp_presentation|wl_surface.*commit' "$raw/wayland-debug.log" > "$raw/commits.log"
```

#### Windows

Use the [PresentMon console](https://github.com/GameTechDev/PresentMon/blob/v2.4.1/README-ConsoleApplication.md)
with v1 metrics and raw QPC. Close all other Aulora instances first.
Keep the PM console log and check it for event or buffer loss before accepting
any results. The additional ETL records provider markers and DXGI Present
starts with thread identity. Use the same elevated Git Bash session throughout.

```sh
prefix=$raw/$mode
printf '%s\n' '{A0102026-7EA4-49E3-B77C-F015AAEB7091} 0xffffffffffffffff 5' \
  '{CA11C036-0102-4A2D-A6AD-F03CFED5D3C9} 0x8000000000000002 5' > "$prefix.providers"
logman create trace AuloraM0a -ets -ct perf -pf "$prefix.providers" -o "$prefix.etl"
trap 'logman stop AuloraM0a -ets' EXIT
PresentMon-2.4.1-x64.exe --process_name aulora-desktop.exe --v1_metrics --qpc_time \
  --output_file "$prefix.pm.csv" --no_console_stats --terminate_on_proc_exit \
  >"$prefix.pm.log" 2>&1 &
pm=$!
sleep 2
kill -0 "$pm"
"$py" qualify.py --manifest "$manifest" --run "$run" --capture "$mode" 2>"$prefix.app.log"
wait "$pm"
logman stop AuloraM0a -ets
trap - EXIT
cat "$prefix.pm.log"
target/debug/examples/etw.exe "$prefix.etl" > "$prefix.etw.csv"
"$py" presentmon.py "$prefix.app.log" "$prefix.etw.csv" "$prefix.pm.csv" \
  > "$prefix.log" 2> "$prefix-margins.txt" || { cat "$prefix-margins.txt" >&2; exit 1; }
tee "$run/$mode-margins.txt" < "$prefix-margins.txt"
grep '^viewport ' "$prefix.app.log" > "$run/$mode-display.txt"
```

The [exporter](crates/ui-gpui/examples/etw.rs) checks ETL loss and retains
raw QPC ticks. [The importer](presentmon.py) matches each PresentMon
QPCTime to exactly one DXGI start on the marker PID and TID. Both timestamps
must lie strictly between phases 0 and 1 of the same disjoint interval and
differ by at most one QPC tick. It checks swap-chain identity and call order,
adds msUntilDisplayed to the PresentMon time and preserves Dropped as a
terminal discard. A missing, duplicated, reordered or ambiguous call fails
the join. Malformed application records also fail the join, even alongside
valid rows. The importer writes the build report, `capture-start,<ns>`,
numeric frame records and the app summary to stdout.

For both calibration and qualification, check all three values on stderr.
They are available only after the marker, DXGI start and PresentMon counts
match the submissions. Early count failures print no margins.
`min_marker_to_dxgi_start_ticks` and `min_marker_to_presentmon_ticks`
measure raw QPC ticks from phase 0 to the DXGI start and to QPCTime,
respectively. `max_abs_presentmon_dxgi_ticks` is the largest absolute
difference between QPCTime and the DXGI start. All three include drops.
A difference above one tick fails the join and identifies the frame and gap.

**Record all three values from the first native Windows capture** and keep
them with each successful capture. Report either minimum of 0 or 1 tick
even if the join subsequently fails. A zero minimum fails the join.
The fixture's 6-tick and 5-tick minima and 1-tick maximum use synthetic
markers and DXGI starts.

Keep all ETLs, private CSVs, addresses and
process identities under target. For an optional separate
cross-check use `"$py" qualify.py --manifest "$manifest" --run "$run" --capture dxgi-check 2>"$raw/dxgi.log"`.
DwmFlush can perturb timing. Sparse DXGI counts cannot identify frame IDs.

The [CSV test fixture](crates/ui-gpui/fixtures/presentmon-2.4.1.csv)
comes from the official 2.4.1 x64 console run with
`--etl_file test_case_2.etl --v1_metrics --qpc_time --output_stdout --no_console_stats`
on [the upstream ETL](https://github.com/GameTechDev/PresentMon/blob/v2.4.1/Tests/Gold/test_case_2.etl).
It retains the header, the first three DXGI rows and the first drop on that
chain. The executable name, PID and address are synthetic. QPC values share
a constant offset of −8,086,500,000 ticks. The test pairs these rows with
synthetic markers. Live application correlation still requires Windows.

#### Common reduction and acceptance

```sh
case "$mode" in
  calibrate) reduction=--calibration ;;
  trace) reduction=--qualify ;;
  *) exit 1 ;;
esac
"$reduce" "$reduction" 60 0.01 < "$raw/$mode.log" > "$raw/$mode.csv" 2> "$raw/$mode-summary.txt"
cat "$raw/$mode-summary.txt"
"$reduce" "$reduction" 60 0.01 < "$raw/$mode.csv" > "$raw/replayed.csv" 2> "$raw/$mode-replay.txt"
cmp "$raw/$mode.csv" "$raw/replayed.csv"
if [ "$mode" = trace ]; then
  for summary in "$raw/$mode-summary.txt" "$raw/$mode-replay.txt"; do
    test "$(grep -Fxc 'qualification-passed,300s' "$summary")" = 1
  done
fi
cp "$raw/$mode.csv" "$raw/$mode-summary.txt" "$raw/$mode-replay.txt" "$run/"
```

Select exactly one reducer mode. `--calibration` requires a ten-second run.
`--qualify` requires a 300-second run with exactly one
`build,debug_assertions=0` record. Every CSV row must preserve the same
zero in the `debug_assertions` column. A missing or enabled assertion
report fails qualification. Use `--diagnostic` for older 16-column CSVs
that end in `wp_version` and lack a build report. For qualification, retain both stderr
summaries and require exactly one `qualification-passed,300s` line in each.
A successful calibration exits zero without that line.

[Reduction](crates/ui-gpui/examples/summarize.rs) starts at
`capture-start`, in nanoseconds on the same relative clock as submit and
display. The first tagged render begins immediately after warm-up. The first
display must arrive within four periods (about 66.7 ms at 60 Hz). Every
complete period before it counts as an empty slot. A late first display
fails even if the rest of the trace is perfect.

The reducer prints two nearest-rank percentiles for current captures and
CSV replays. **Gate p95** uses all renders submitted in the half-open window
`capture_start_ns ≤ submit_ns < capture_start_ns + duration_s × 1,000,000,000`.
This includes lead-in frames and discards, even if feedback arrives later.
Submissions exactly at the scheduled end or later belong to the coverage
tail. **App p95** uses every tagged render, including that tail. Only gate
p95 determines whether the five-minute run meets the render time limit.

Use either one raw log or one CSV. Both importers split raw records at LF
or CRLF. For reserved prefixes and summary detection only, trim whitespace,
collapse each interior run to one ASCII space and map only ASCII `A–Z` to
`a–z`. Whitespace is Unicode White_Space plus U+001C–U+001F, exactly
U+0009–000D, U+001C–0020, U+0085, U+00A0, U+1680, U+2000–200A, U+2028,
U+2029, U+202F, U+205F and U+3000. Leave all other characters unchanged.

Both importers reserve the prefixes `build,`, `capture-error`, `capture-start`, `qpc`,
`dxgi`, `render`, `submit`, `present` (including `presentation clock`),
`wp_presentation`, `flags`, `output`, `discard` and `frame,`. The original
line must match the complete record grammar. Ignore unrelated diagnostics.
The Windows app log must contain no terminal feedback or Wayland metadata.
The join supplies the feedback. Reject numeric frame rows with four or more
comma-separated fields outside CSV mode. A replay CSV must start with its
header and contain only frame rows after it.

Check numeric spelling before conversion in raw records, replay CSVs and
the fields used by the Windows join. Unsigned integers match
`0|[1-9][0-9]*`. Milliseconds accept that integer form or
`[0-9]+\.[0-9]+`. Signs, exponents, underscores, leading or trailing dots
and non-ASCII digits are invalid. Swap-chain addresses use the producer's
`0x` prefix and up to 16 hexadecimal digits, including any zero padding.

A line is summary-like if the normalized text contains `app render samples`
anywhere or starts with `10s`, `10 s`, `300s` or `300 s` followed by a space,
`·` or end of line. Reject it unless the **original** line matches
`(10|300)s · <count> app render samples · p95 <milliseconds> ms` in full,
with an unsigned count that fits `usize` and a finite `f64` p95.

- A raw log must contain exactly one complete summary in the form
  `300s · 18001 app render samples · p95 1.000 ms`. The duration must match
  the mode (10s or 300s), the unsigned integer count must match the frames,
  and the app rounds its unsigned decimal p95 to three decimal places.
  In milliseconds, the reducer requires
  `abs(reported_p95 - app_p95) ≤ 0.0005 + f64::EPSILON × app_p95`,
  where `app_p95` is recomputed from all tagged samples. The gate uses
  full recorded precision without this rounding tolerance.
- Frame IDs must be contiguous from zero. Each frame must have exactly one
  finite, positive render duration, one submission and one terminal result
  (presented or discarded). Submission times increase strictly in ID order.
  A presentation cannot precede its submission.
- For current captures and CSV replays, each render must fit within the
  interval from the previous submission to its own, including discards.
  Frame zero uses the presentation clock epoch (relative time zero) because
  its timer starts after that epoch but just before reading `capture-start`.
  A scheduling pause between those reads counts toward the first render.
  For an interval of `d` milliseconds, require `render_ms ≤ d + 0.5` for
  timer tolerance. For Wayland clock 4, add `1 + d / 2000` milliseconds
  for the remaining clock correction and 500 ppm of drift between the
  render and submission clocks.
- Submissions start at or after capture start. The final submission must
  reach the scheduled end. It and every presentation must arrive by the end
  of the one-second callback drain, three seconds past the scheduled end.
  The penultimate submission must arrive by the end of the two-second tail.
  For Wayland clock 4 only, extend that penultimate cutoff by two target
  periods (rounded up to whole nanoseconds) plus 500 ppm of the interval
  from capture start through the tail (6 ms for calibration or 151 ms for
  qualification). This allows for drift between CLOCK_MONOTONIC_RAW and
  CLOCK_MONOTONIC. The drain deadline stays fixed.

The reducer applies **no submission cadence caps**. Paint times vary,
queued frames can submit in bursts, and stalls can shift the next repaint.
Counting submissions over a window or the whole run can reject these honest
captures and cannot reliably detect deliberate padding. The [threat model](#threat-model)
excludes that case. Presentation feedback determines which refreshes were missed.

Discards have blank presentation fields. Each reported refresh rate must
fall within the requested tolerance, and each period must be within 1 ns
of the first. Presentation times and slot indices cannot go backwards.
Sequence differences identify refreshes. Without sequences the reducer
accumulates rounded inter-display intervals. It fits the period between
the first and last displayed refresh
and checks ≤0.1% drift and ≤¼ period maximum residual. Compare phase and
period with the platform trace. Check coverage past the last slot and
evaluate the target rate times the scheduled duration, rounded to the
nearest whole slot (600 or 18,000 slots at 60 Hz). Multiple presentations
in one slot count once. Retain all rows for replay, including the start
timestamp and Wayland protocol version.

Calibration and qualification reject historical formats. Wayland requires
protocol v2, clock 1 or 4, a single nonzero output ID for displayed frames
and all three flags (vsync, hw_clock and hw_completion) on each display.
For investigation only, use `"$reduce" --diagnostic 60 0.01`.
Diagnostic mode never emits the pass line. A completed diagnostic exits 2
even when it reports threshold failures. Invalid input can stop reduction
earlier with another nonzero status. Clock drift and residual checks still
apply to the current format. A v1 compositor cannot supply a capture
through the v2 hook.

The numbered calibration deliberately pauses for 100 ms at ID 120. Frames
119 and 120 must both display, at least 90 ms and three slots apart. Frame
120 must take at least 99 ms to render. Preserve a sanitized cross-check report in
`$run/cross-check.txt`. Stop on missing feedback, capture errors, trace loss,
a failed clock check, absent pause or ambiguity. Escalate within the
architecture's 0.5–1 week instrumentation budget. Retain failures.

For every five-minute trace and CSV replay the reducer exits nonzero for
**gate p95 above 16.7 ms**, **more than 90 misses during
the five minutes**, or **two or more consecutive empty slots after first display**.
Lead-in misses count toward the 90 and are reported separately. The longest
gap excludes them and includes any trailing misses. The four-period startup
limit also applies to the ten-second calibration, whose deliberate pause is
exempt from the five-minute performance gates. Render time spans
GPUI shell render entry through layout and final canvas paint. Each run must
pass independently, with both license checks and unchanged D10 inputs.
The owner deferred review of these results on 17 December 2026.

### 5. Replay the interaction cases

Use the [focus fixture](crates/ui-gpui/fixtures/trace.txt) on an isolated
single-display desktop. Disable global shortcuts that intercept the test
chords and record any changes. Keep the 1440 × 900 content area foreground
and unobscured. Do not type or move the mouse during injection. Measure the
**content origin** from the primary display's upper left in logical pixels
(points on macOS). Set `left` and `top` to those integers. For example, a
centered borderless content area on 1920 × 1080 at 1× starts at 240,90.
Verify the position before each run, including compositor decorations.

[The external driver](os_replay.py) starts the app in `--focus-observe`
mode with `--focus-preflight`. Select a US keyboard layout before launch
and leave it active. GPUI reports the app's layout ID and scale. The driver
rejects unknown or unsupported values before injection. It then moves the
unpressed pointer to content point (573, 513), or (605, 513) if already
there. The app must report the target within 0.5 logical pixels per axis
before the first cycle. On `capture-error`, check origin, scale, layout and
input access. The CSV retains the observed preflight point, layout and scale.
Choose the matching command.

- **Windows** uses SendInput with the foreground process ID checked before
  each action. Use US `00000409` and 100% scaling. The driver checks 96 DPI
  for both the system and target window before each send and normalizes
  physical pixel centers on the primary display. Use the same desktop and
  privilege level for driver and app.
- **macOS** uses CGEventPost. Install `pyobjc-framework-Quartz` and
  `pyobjc-framework-Cocoa` into the Python environment and grant Accessibility
  access to the driver host. Select U.S. or ABC (`com.apple.keylayout.US`
  or `com.apple.keylayout.ABC`) at 2×. Disable input methods such as Japanese
  or Pinyin. The app reads the active input source separately from GPUI's
  base layout. Require matching `input_source` and `layout` IDs in the CSV.
  A missing or different source fails preflight or stops replay at the
  next observation. Use standard function keys. For physical
  F6–F10 use Fn if required by the keyboard settings. Ctrl+W maps to Cmd+W.
- **Native Wayland** uses python-evdev and uinput. Install `python3-evdev`
  and use a test account already authorized for `/dev/uinput`. Supply the
  actual single-output dimensions at 1× as `width` and `height`. Select
  the XKB layout `English (US)`. The compositor must accept the virtual
  keyboard and absolute mouse on the active seat. Wayland offers no global
  foreground PID check to this client.
  The app checks window activation and stops on layout changes.

```sh
case "$os" in
  windows) python os_replay.py "$app" --run "$run" --origin "$left" "$top" ;;
  macos) python3 os_replay.py "$app" --run "$run" --origin "$left" "$top" ;;
  linux-wayland) python3 os_replay.py "$app" --run "$run" --origin "$left" "$top" --screen "$width" "$height" ;;
esac > "$run/focus-os.csv"
awk -F, 'NR>1 && ($12!="true" || $13!="true") {bad=1} END {exit (bad || NR!=612)}' "$run/focus-os.csv"
```

Require all 611 observations across 100 cycles and the tail. After the
cycles, verify Shift+Tab from the paper reaches Find in document, Right reaches Copy document text
and Tab returns to the paper. Shift+Tab must restore Copy document text before Left
selects Find in document. Tab and F6 return to the paper and composer. Check focus,
the alternating 808/840 widths, tab order and surviving active ID. Pointer
coordinates and pane widths allow ±0.5 logical pixels. Action, focus and tab
checks are exact. Sends follow cumulative deadlines from the initial focus
observation. A separate reader timestamps replies. Both sender (`sent_us`)
and handler (`actual_us`) intervals must be within ±8 ms of the fixture delay,
including 16 ms drag steps. `send_jitter_us` is the signed sender interval
error. `round_trip_us` measures send to receipt of the observation and has
no separate gate. Zero-delay start rows sample state without injection and
leave the round trip blank. Retain failed and partial captures.
The separate `"$app" --focus-replay > "$raw/focus-gpui.csv"`
integration test dispatches inside GPUI and cannot establish native delivery.

If the desktop blocks injection (Windows integrity or desktop isolation,
macOS event-posting restrictions, or no usable uinput seat on Wayland),
record the exact reason and **require a separate physical-input run**.
WSLg here has a root-only uinput device and cannot qualify. Run
`"$app" --focus-observe > "$run/focus-physical.csv"` and follow the fixture
with a physical keyboard and mouse, including each pointer coordinate,
the full 100 cycles and tail. Keep a separate recording of native delivery
and the observed intervals. The app closes after the last observation.
Document any deviation and leave timed qualification open if the bounds
cannot be met. Exercise physical F7 and F10 during the separate IME and
reader cases even after an automated pass. Record intercepted keys as failures.

```sh
"$app" --ime-replay > "$raw/ime.tsv"
awk -F '\t' '$1!=NR || $6!="true" {bad=1} END {exit (bad || NR!=20)}' "$raw/ime.tsv"
cp "$raw/ime.tsv" "$run/"
```

- During the IME launch, compose [the 20 strings](crates/ui-gpui/fixtures/ime.txt)
  in order in Design. Use Japanese for rows 1–7, simplified Pinyin 8–9 and
  12–13, traditional 10–11 and Korean 14–20. Use native preedit and candidate
  selection, commit once and press F7 after each result to record and clear.
  Close after row 20. TSV fields are row, expected, observed (escaped),
  preedit count, commit count and pass. Check exact spaces and Unicode.
  Count nonempty text replacements and unmarking active preedit as commits.
  Record engine versions and deviations separately. Require 20/20.
- Launch the native reader and inspector before the next block. Use
  [reader.md](crates/ui-gpui/fixtures/reader.md) and the independent control
  manifest. Record versions, verbosity, commands and allowed speech variants
  first. For each fresh window enter the indicated state, capture with F10
  after every step and close to advance. Use a new state suffix for any
  extra restart. Save matching inspector dumps, transcripts, actions, counts
  and discrepancies in the corresponding state directory.

```sh
for state in initial scrolled general board notes roadmap guide reorder close servers switcher accountMenu composeMenu leftTabs rightTabs palette newTab tabCommands searchCommand caret live enter space; do
  dest="$run/reader/$state"
  mkdir -p "$run/reader"
  mkdir "$dest"
  printf 'Reader state %s\n' "$state"
  "$app" --reader > "$dest/gpui.txt"
  test -s "$dest/gpui.txt"
done
```

Require 100% of controls and behaviors in every state with zero unexplained
mismatches. Review all evidence for private data before adding it to Git.

### Cross-check the Rust hooks from Linux

```sh
rustup target add x86_64-pc-windows-msvc aarch64-apple-darwin
export PATH="/usr/lib/llvm-19/bin:$PATH"  # Debian llvm-rc
python3 qualify.py --check --target x86_64-pc-windows-msvc
python3 qualify.py --check --target aarch64-apple-darwin
```

The Apple cross-check enables runtime shaders and the header generator in
the staged Apple tree. Cargo warns about the altered path override. Native
builds keep the original generator and require Xcode. Neither cross-check
links or runs a native executable. Native CI uses `python qualify.py --smoke`
twice for a debug build and a short hook exercise. Linux CI sets
`AULORA_X11_SMOKE=1` under Xvfb to check debug submissions without Wayland
presentation feedback. Only the exact value `1` enables this debug path.
The smoke check accepts the X11 banner only when it set that value for the
Linux child. On headless macOS runners a discarded drawable also
confirms the Metal callback ran. Only release
builds qualify, with the same presentation timing requirements.

## Accessibility implementation

The [manifest](crates/ui-gpui/fixtures/controls.txt) defines expected IDs,
roles, names, actions, states and order independently of the emitted tree.
The [tests](crates/ui-gpui/src/tests.rs) also check parent lists and positions.
GPUI 0.3's debug JSON omits author IDs, disabled, popup, hidden, modal, live and text
selection properties. Test-only mirrors expose these via tooltip and role
description. Native dumps require separate platform inspection. The composer
uses a synthetic AccessKit TextRun with scaled character geometry, directed
selection and SetTextSelection. It is a single-line left-to-right fixture.
The optional `cargo test --locked -p aulora-ui-gpui screenshot -- --ignored`
needs a wgpu adapter and writes `target/gpui-01g-{initial,switcher,server-list}.png`.
It also writes `target/gpui-m0b-{connecting,delivery,stalled,offline,denied,unread,divider,jump,message-menu}.png` from a
scripted live connection. No server is needed.

## Assets and notices

[The inventory](licenses/inventory.toml) records each locked third-party
name, version, source, checksum, published license expression, notices,
redistribution notes and review status. The [checker](licenses/src/main.rs)
compares it with the lockfile and locked Cargo metadata without rewriting
either. Review new licenses against [the policy](deny.toml) before adding
entries. Policy checking covers published metadata. Packaging still requires
inspection of the actual binaries and bundled native libraries. Maintain the
non-crate records by hand and keep planned components out of distributions.

The copy icon is original to the native client. The other SVGs come from [Ember Loam](../mockups/rust-app/01-ember-loam.html) and
[01g](../mockups/rust-app/01g-ember-loam.html).
Static [DM Sans](crates/ui-gpui/assets/fonts/dmsans-OFL.txt) and
[Space Grotesk](crates/ui-gpui/assets/fonts/spacegrotesk-OFL.txt) faces from
Google Fonts are bundled under their OFL licenses. The composer adapts GPUI's
Apache-2.0 input example. See [the upstream notice](crates/ui-gpui/GPUI-LICENSE-APACHE).
