# The 2.0 web client

A Cargo workspace of its own, so that Wasm dependencies stay out of the desktop and server
builds.

## Decision: Leptos

The plan allows GPUI web only if accessibility, IME and browser support all pass. **Accessibility
fails in every browser**, so the web client uses Leptos 0.8.23 and semantic HTML.

One small app was built in GPUI web 0.3.0 and in Leptos: sign-in, a channel list, 10,000 messages of
varying height, a composer and a long document, in both themes. Both ran the same checks on
28 December 2026 in Chromium, Firefox and WebKit from Playwright 1.64.1, on macOS and Linux, at
desktop and phone sizes ([run 52202491810](https://github.com/chark1es/Aulora/actions/runs/52202491810),
commit `fc3a43d0`, which still has the GPUI version).

| | GPUI web | Leptos |
| --- | --- | --- |
| Names, roles, states, live region, outline | Nothing in any browser. The page is a canvas and a hidden text area | Pass in all |
| Composition through Chromium's own input path (Japanese, Chinese, Korean) | Pass | Pass |
| Sign in and send by keyboard only | Pass where it starts | Pass |
| Select and copy a message | Not possible in any browser | Pass |
| Copy and paste in the composer | The paste didn't arrive in any browser | Pass |
| The reader's text size at 200% | Ignored in all | Pass |
| Page zoom at 200%, reduced motion | Pass where it starts | Pass |
| Start, median of 5 on macOS: Chromium, Firefox, WebKit | 265, 8,867 and 560 ms | 92, 134 and 252 ms |
| Wasm: raw, gzip, brotli | 8,911, 3,016 and 2,085 kB, with fonts | 374, 122 and 101 kB |
| Fonts apart from Wasm: raw, brotli | — | 262 and 118 kB |

GPUI 0.3.0 leaves its accessibility callbacks empty on the web, so this can't be fixed from the
outside. In Firefox on macOS it also drew Arabic as empty boxes.

**These failures in that run say nothing about GPUI**, and the choice doesn't rest on them:

- Scrolling. The check expected the height of all 10,000 rows, and GPUI's list reports only the rows
  that it has measured. Its scrolling cost is unknown.
- The strict policy. The logged errors came from Playwright's screenshots in WebKit and from leaving
  the page in Chromium.
- Scripted composition events at desktop size. Chromium's real input path passed.
- Starting in Firefox on Linux. That machine offered no WebGL2 or WebGPU.

**The same run found four gaps in the Leptos version.** Each now has a fix, and the check stays:

| Gap | Cause |
| --- | --- |
| Home didn't bring the first message into view | The list still followed the newest message and jumped back |
| Tab stopped at an unnamed element in Firefox | Firefox makes every scroller a tab stop |
| The strict policy reported an error in WebKit | Playwright adds a `<style>` element for each screenshot. The policy is unchanged |
| Scrolling fell short in WebKit and in Chromium at phone size, on Linux only | See [scrolling](#scrolling) |

Four more came up on the way:

- A screenshot showed that the newest message could open below the edge of the screen.
- WebKit reported a `ResizeObserver` loop, because the timeline drew rows from inside a size report.
  It now measures new rows before they are painted.
- Focus was lost when older messages loaded. Leptos's `<For>` moves rows that were already there when
  others come before them. The timeline now places its own rows and never moves one.
- Quick arrow keys lost steps, because each step started from the row that still had the focus.

### Scrolling

The check now first scrolls a plain page the same way, so that its distance separates the machine
from the list. In [run 52206836906](https://github.com/chark1es/Aulora/actions/runs/52206836906) both
moved 36,000 px at desktop size in every browser on both systems, with WebKit on Linux
among them. So the list was the cause: it corrected the scroll position while someone scrolled. It
now waits for a pause.

Frames during that scroll, as median and 95th percentile on Linux: 16.7 and 33.4 ms in Chromium,
17.1 and 17.1 ms in Firefox, 16.0 and 17.0 ms in WebKit. These machines draw without graphics
hardware, so they compare changes and don't predict a real computer.

### What needs real devices

VoiceOver, NVDA, Orca and TalkBack. Real input methods, above all on phones. Selection handles,
momentum scrolling and the on-screen keyboard in iOS Safari and Android Chrome. Playwright's WebKit
isn't Safari, and CI machines have no graphics hardware.

## Layout

| Path | What it is |
| --- | --- |
| [`crates/theme`](crates/theme/src/lib.rs) | Ember Loam as CSS, from `aulora-tokens` |
| [`crates/ui`](crates/ui/src/lib.rs) | The components, with the [timeline](crates/ui/src/rows.rs) |
| [`trial`](trial/leptos/src/lib.rs) | The trial's screens, which the [browser checks](trial/tests/trial.spec.mjs) run on |

`trial/build.sh` writes `dist/`. `rust-web.yml` fails when any check fails in any browser.
