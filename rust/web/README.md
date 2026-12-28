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

## Add a feature

Each feature is a crate of its own in `features/<name>`, so packages can work side by side.

1. Implement [`Feature`](crates/client/src/feature.rs): its name, its label on the rail, its home and
   whether this server offers it. It draws every [`Route`](../crates/api-client/src/route.rs) whose
   `feature()` is its name. The routes already exist.
2. Implement [`View`](crates/shell/src/lib.rs): `view(shell, place)` draws one view with one `<h1>`,
   and `badge(shell)` says what waits.
3. Add one line to `features()` in [`apps/web`](apps/web/src/lib.rs).

[`Shell`](crates/shell/src/shell.rs) gives a feature what it needs:

| | |
| --- | --- |
| `live()` | Streams, commands and signals over the page's one socket. Views of the same stream share it |
| `http()` | Queries |
| `local()`, `storage()` | The account's encrypted store: drafts, cached records, the outbox. It is open, or known not to work, before the first view is drawn |
| `go`, `replace`, `route()` | Addresses. Plain links to a `Route` work by themselves |
| `protect(unsaved)` | Keeps the view and asks before the page closes |
| `say(text)` | Speaks through the shell's live region |
| `offers(capability)`, `user()`, `link()` | The server, the account and the connection |

The shell drops all views when the session ends, keeps the five most recent ones mounted while they
are hidden, moves focus to a new view's heading, and purges what was cached for a stream that this
account may no longer read. `place.visible` says whether anyone sees the view.

[`crates/demo`](crates/demo/src/room.rs) has a conversation written this way. The identity package
replaces `sign_in` in `apps/web` and calls `shell.signed_in()` once the cookie is set.

## An account in memory

IndexedDB answers only later, so [`crates/storage`](crates/storage/src/lib.rs) holds the whole
account in memory and stores its changes. Synthetic messages of about 80 characters, searchable, in
channels of 500, on CI machines (runs 52207788757 and 52209709123):

| Messages | Browser | Open | Wasm memory | JS memory | Newest page of a channel |
| --- | --- | --- | --- | --- | --- |
| 10,000 | Chromium | 91 ms | 6.3 MB | 16.1 MB | 1 ms |
| 10,000 | Firefox | 62 ms | 6.3 MB | not reported | 3 ms |
| 10,000 | WebKit | 107 ms | 6.3 MB | not reported | 3 ms |
| 100,000 | Chromium | 953 ms | 48.9 MB | 53.5 MB | 1 ms |
| 100,000 | Firefox | 531 ms | 48.9 MB | not reported | 2 ms |
| 100,000 | WebKit | 922 ms | 48.9 MB | not reported | 2 ms |

Every run of `rust-web.yml` prints these for each browser. Phones still need measuring.

Views wait for the store to open. When a page is hidden or goes away, the writes that IndexedDB
hasn't confirmed go to `localStorage`, still encrypted, and the next start applies them unless
something newer was stored: see [`journal.rs`](crates/storage/src/journal.rs).

## Layout

| Path | What it is |
| --- | --- |
| [`apps/web`](apps/web/src/lib.rs) | The signed-in client: the shell and the list of features |
| [`apps/guest`](apps/guest/src/lib.rs) | The guest page. A separate program: no member cookie, no stored data, none of the client |
| [`crates/client`](crates/client/src/lib.rs) | The page's socket and requests, driven by [`aulora-api-client`](../crates/api-client/README.md), which also has every [route](../crates/api-client/src/route.rs), and the [feature interface](crates/client/src/feature.rs). No views |
| [`crates/shell`](crates/shell/src/lib.rs) | The frame around the features: gate, session, navigation, kept views, notices, updates, themes and [push](crates/shell/src/push.rs) |
| [`crates/storage`](crates/storage/src/lib.rs) | Runs [`aulora-storage`](../crates/storage/README.md) over IndexedDB, with one Web Lock for each account |
| [`crates/theme`](crates/theme/src/lib.rs) | Ember Loam as CSS, from `aulora-tokens` |
| [`crates/ui`](crates/ui/src/lib.rs) | The components, with the [timeline](crates/ui/src/rows.rs) |
| [`crates/bundle`](crates/bundle/src/main.rs) | Assembles the pages, the service worker and `headers.json`, which says what a server sends with each file |
| [`crates/fake`](crates/fake/src/main.rs), [`crates/harness`](crates/harness/src/lib.rs), [`crates/demo`](crates/demo/src/lib.rs) | For browser tests only |
| [`trial`](trial/leptos/src/lib.rs) | The trial's screens, which the [component checks](trial/tests/trial.spec.mjs) run on |

`./build.sh <package> <name>` writes `dist/<name>`, and `trial/build.sh` writes the trial to `dist/`.
The [platform checks](tests/harness.spec.mjs) cover storage, the connection, the gate, the worker and
the guest page. The [shell checks](tests/demo.spec.mjs) cover everything around the features.
`rust-web.yml` fails when any check fails in any browser.
