# Aulora desktop shell · M0a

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
```

## Controls and scope

- Tab and Shift+Tab traverse controls. Enter or Space activates a focused
  button with an action. F6 switches between pane contents. Sidebar navigation
  focuses the local chat draft, document or placeholder for the selected view.
- Drop on the left edge indicated by the marker to insert before a tab. Drop
  on the plus target to append. Alt+Shift+Left/Right works on the tab or its
  close target. It leaves composer shortcuts alone. Use the 24 px close
  target or Ctrl+W (Cmd+W on macOS) to close a tab. Closing the last tab in
  a split collapses that pane. Closing the final window tab exits.
- Drag the divider or focus it and press Left/Right for 16 px steps. The
  1112 px window minimum reserves 296 px for navigation and 408 px per pane.
  Smaller allocations keep the minimum pane widths and clip overflow. The
  divider locks at 50% there. Widening or reopening restores the desired ratio.
- Wheel over either pane. Use Up/Down on messages and Up/Down or Page Up/Down
  on paper. Design and General have independent single-line drafts. The
  roadmap is read only. Other tab bodies are placeholders. Calls, search,
  sending, server changes, sharing and reactions are visual fixtures.
- The [workspace model](crates/workspace/src/lib.rs) supports four leaves.
  Each tab ID identifies a view. Callers can associate multiple IDs with one
  document and keep independent view state. The Ridgeline UI renders two
  leaves and limits drag gestures to the current strip.

## Qualification status

**Checkpoint A stays blocked.** No reference desktop, native reader or platform
IME pass has been recorded. Both D10 digests match the working tree. The baseline
still needs a committed architecture and a verified commit ID. Cross-checking Rust types cannot establish what a compositor presented
or what a reader spoke.

### Diagnostic evidence only

The [GPUI tests](evidence/m0a/gpui.txt) exercise the synthetic focus, reader
and input protocols. [D11 results](evidence/m0a/licenses.txt) cover the lock,
inventory and assets. The [existing screenshot](../mockups/rust-app/shots/m0a-gpui-shell.png)
is from an earlier WSLg XWayland release window.

WSLg diagnostics use Debian 13 under WSLg 1.0.79, Weston Wayland at 60 Hz,
1440 × 900 logical pixels at 1× and Mesa 25.0.7-2+deb13u1 llvmpipe (LLVM
19.1.7). Clock 4 is CLOCK_MONOTONIC_RAW. Weston reported a period of
16,666,666 ns and zero sequence numbers. These results measure Weston,
with no physical scanout evidence.

The [anchored rerun](evidence/m0a/wslg-anchored/) starts at slot zero,
recovers six empty slots around the calibration pause and records **7,089
misses in 18,000 slots** with render p95 13.373757 ms. All 603 live focus
observations matched. The requested 16 ms steps took 16.230–85.281 ms.
Compilation and tests overlapped the trace. All presentation flags were zero.
These software estimates cannot qualify the desktop.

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
with 60 Hz to verify their archived indices. Legacy mode cannot qualify a run.

## Reference-hardware qualification runbook

Run from `rust/` on **each** physical desktop. Use only the synthetic fixtures.
Follow the [M0a protocol](../docs/rust-redesign/architecture.md#m0-work-packages)
and [evidence requirements](../docs/rust-redesign/architecture.md#reproducible-evidence).

### 1. Freeze the inputs before measuring

1. Commit the architecture, [D10 table](../docs/rust-redesign/architecture.md#d10-pace-rule),
   generator, fixture digest, manifest and scripts before qualification.
   Use a clean checkout. Run the first command once on the frozen commit,
   retain [baseline.txt](evidence/m0a/baseline.txt) in Git and run the second
   command before every run and again at Checkpoint A. On Windows substitute
   python for python3.

   ```sh
   python3 baseline.py --freeze
   python3 baseline.py --verify
   ```

   [baseline.py](baseline.py) records HEAD, the exact mapping with separator,
   and 19 LF-terminated week cells including both M9 alternatives. It checks
   both SHA-256 digests against the values in the committed architecture,
   the recorded ancestor and the working tree. An uncommitted draft cannot
   pass verification. The [generator](crates/ui-gpui/src/chat.rs) uses seed
   `0xA0102026`, 996 history rows and four fixed messages.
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
  `wp_presentation` and an active AT-SPI bus. On Debian 13 install the build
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

Install rustup, Python 3 and cargo-deny 0.22.3 everywhere. Install Noto CJK
fonts where needed and confirm the corpus displays without missing glyphs.

### 3. Build and prepare the run

Use Bash on macOS and Linux or elevated Git Bash on Windows. On Windows put
[PresentMon-2.4.1-x64.exe](https://github.com/GameTechDev/PresentMon/releases/tag/v2.4.1)
on PATH. Use Python 3.10+. Run the workspace checks above first.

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
"$py" qualify.py
app=target/release/aulora-desktop$ext
reduce=target/debug/examples/summarize$ext
```

[qualify.py](qualify.py) replaces disposable copies under
`target/qualification/` and applies Cargo's command-local path override.
It prints SHA-256 for the pristine tree (sorted relative UTF-8 filenames,
NUL and binary SHA-256 per file, excluding Cargo's .cargo-ok), the UTF-8
unified patch and the executable. Keep the original registry untouched.
Do not rebuild the app during a run. Recheck the hashes across all three
runs and retain each build record.

For each desktop repeat sections 3–5 with `n=1`, `n=2`, then `n=3`.
Start each run in a new directory. Keep raw captures in ignored target storage.

```sh
n=1
run=evidence/m0a/$os/run-$n
raw=target/$os-$n
mkdir -p "evidence/m0a/$os"
mkdir "$run" "$raw"
"$py" baseline.py --verify
"$py" qualify.py --record "$run"
git rev-parse HEAD > "$run/commit.txt"
cp crates/ui-gpui/fixtures/messages.sha256 "$run/"
```

Use a single window and surface generation. Do not resize the OS window,
change displays or cover the app. The warm-up drives the renderer for three
seconds. Capture continues two seconds beyond the requested duration and
drains callbacks for one second. The window closes automatically.

### 4. Calibrate, then measure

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

```sh
"$app" --"$mode" 2>"$raw/$mode.log"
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
  Missing output identification or any missing bit among the first three
  makes the result diagnostic only. Keep raw protocol logs local.

```sh
WAYLAND_DEBUG=client "$app" --calibrate 2>"$raw/wayland-debug.log"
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
"$app" --"$mode" 2>"$prefix.app.log"
wait "$pm"
logman stop AuloraM0a -ets
trap - EXIT
cat "$prefix.pm.log"
target/debug/examples/etw.exe "$prefix.etl" > "$prefix.etw.csv"
"$py" presentmon.py "$prefix.app.log" "$prefix.etw.csv" "$prefix.pm.csv" > "$prefix.log"
grep '^viewport ' "$prefix.app.log" > "$run/$mode-display.txt"
```

The [exporter](crates/ui-gpui/examples/etw.rs) checks ETL loss and retains
raw QPC ticks. [The importer](presentmon.py) matches each PresentMon
QPCTime to exactly one DXGI start on the marker PID and TID between phases
0 and 1. It checks swap-chain identity and call order, adds msUntilDisplayed
to the start time and preserves Dropped as a terminal discard. A missing,
duplicated, reordered or ambiguous call fails the join. The importer emits
only numeric frame records and the summary. Keep all ETLs, private CSVs,
addresses and process identities under target. For an optional separate
cross-check use `"$app" --calibrate --dxgi-check 2>"$raw/dxgi.log"`.
DwmFlush can perturb timing. Sparse DXGI counts cannot identify frame IDs.

#### Common reduction and acceptance

```sh
"$reduce" 60 0.01 < "$raw/$mode.log" > "$raw/$mode.csv" 2> "$raw/$mode-summary.txt"
cat "$raw/$mode-summary.txt"
if grep -q 'DIAGNOSTIC ONLY' "$raw/$mode-summary.txt"; then exit 1; fi
"$reduce" 60 0.01 < "$raw/$mode.csv" > "$raw/replayed.csv"
cmp "$raw/$mode.csv" "$raw/replayed.csv"
cp "$raw/$mode.csv" "$raw/$mode-summary.txt" "$run/"
```

[Reduction](crates/ui-gpui/examples/summarize.rs) anchors slot zero to the
first displayed ID. It checks one submission and one terminal result per
render, including discards (blank presentation fields). Sequence differences
identify refreshes. Without sequences it adds each rounded inter-display
interval to the previous slot. It fits a period to the first and last
displayed refresh and requires ≤0.1% drift and ≤¼ period maximum residual.
These are instrumentation checks. Compare the phase and period with the
platform trace. Software-only Wayland diagnostics instead round elapsed time
from the first presentation against the nominal period. The reducer checks
coverage past the final slot and evaluates exactly 600 or 18,000 slots.
Duplicates count once. Retain the extra rows for replay. Use the reducer's
active-frame p95, excluding the coverage tail, for the gate.

The numbered calibration deliberately pauses for 100 ms at ID 120. Verify
the multi-refresh gap after 119. Preserve a sanitized cross-check report in
`$run/cross-check.txt`. Stop on missing feedback, capture errors, trace loss,
a failed clock check, absent pause or ambiguity. Escalate within the
architecture's 0.5–1 week instrumentation budget. Retain failures.

Every five-minute run needs nearest-rank **render p95 ≤16.7 ms**, **≤90
misses in 18,000 refreshes and no consecutive misses**. Render time spans
GPUI shell render entry through layout and final canvas paint. Each run must
pass independently, with both license checks and unchanged D10 inputs.
The owner decides Checkpoint A.

### 5. Replay the interaction cases

Use only synthetic inputs. On Mac hold **Fn** for F6 through F10, including
F8, F9 and F10, or enable “Use F1, F2, etc. keys as standard function keys”.

```sh
"$app" --focus-replay > "$run/focus.csv"
awk -F, 'NR>1 && $12!="true" {bad=1} END {exit (bad || NR!=604)}' "$run/focus.csv"
"$app" --ime-replay > "$raw/ime.tsv"
awk -F '\t' '$1!=NR || $6!="true" {bad=1} END {exit (bad || NR!=20)}' "$raw/ime.tsv"
cp "$raw/ime.tsv" "$run/"
```

- Leave the live window alone for [focus replay](crates/ui-gpui/fixtures/trace.txt).
  After two seconds the in-app driver dispatches keyboard and mouse events
  via GPUI, using logical content coordinates. It schedules 16 ms pointer
  steps, records observed microseconds and verifies every focus stop,
  584/616 widths, tab order and surviving active ID. Inspect timing deviations.
  Require 100 complete cycles and the three-step tail.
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
for state in initial scrolled general board notes roadmap guide reorder close caret live enter space; do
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
the disposable copy. Cargo warns about the altered path override. Native
builds keep the original generator and require Xcode. Neither cross-check
links or runs a native executable. Native CI uses `python qualify.py --smoke`
for a debug build and a short hook exercise. Only release builds qualify.

## Accessibility implementation

The [manifest](crates/ui-gpui/fixtures/controls.txt) defines expected IDs,
roles, names, actions, states and order independently of the emitted tree.
The [tests](crates/ui-gpui/src/tests.rs) also check parent lists and positions.
GPUI 0.3's debug JSON omits author IDs, disabled, popup, live and text
selection properties. Test-only mirrors expose these via tooltip and role
description. Native dumps require separate platform inspection. The composer
uses a synthetic AccessKit TextRun with scaled character geometry, directed
selection and SetTextSelection. It is a single-line left-to-right fixture.
The optional `cargo test --locked -p aulora-ui-gpui screenshot -- --ignored`
needs a wgpu adapter and writes `target/m0a-offscreen.png`.

## Assets and notices

[The inventory](licenses/inventory.toml) records each locked third-party
name, version, source, checksum, published license expression, notices,
redistribution notes and review status. The [checker](licenses/src/main.rs)
compares it with the lockfile and locked Cargo metadata without rewriting
either. Review new licenses against [the policy](deny.toml) before adding
entries. Policy checking covers published metadata. Packaging still requires
inspection of the actual binaries and bundled native libraries. Maintain the
non-crate records by hand and keep planned components out of distributions.

The SVGs come from [Ember Loam](../mockups/rust-app/01-ember-loam.html).
Static DM Sans and Space Grotesk faces from Google Fonts are bundled under
[their OFL licenses](crates/ui-gpui/assets/fonts/). The composer adapts GPUI's
Apache-2.0 input example. See [the upstream notice](crates/ui-gpui/GPUI-LICENSE-APACHE).
