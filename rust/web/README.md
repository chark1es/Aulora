# The 2.0 web client

A Cargo workspace of its own, so that Wasm dependencies stay out of the desktop and server
builds.

## Renderer trial

`trial/` holds one small app in GPUI web and in Leptos: sign-in, a channel list, 10,000 messages
of varying height, a composer and a long document, in both Ember Loam themes. Both draw
[the same state](trial/state/src/lib.rs) and run [the same checks](trial/tests/trial.spec.mjs) in
Chromium, Firefox and WebKit at desktop and phone sizes. The plan's rule decides: GPUI only if
accessibility, IME and browser support all pass, otherwise Leptos.

The `report` job of `rust-web.yml` prints the results. The decision is recorded here once it has run.

## Parts

| Crate | What it is |
| --- | --- |
| [`client`](crates/client/src/lib.rs) | The version gate, the socket's rules, every [route](crates/client/src/route.rs) and the [feature interface](crates/client/src/feature.rs). No views |
| [`storage`](crates/storage/src/lib.rs) | Runs [`aulora-storage`](../crates/storage/README.md) over IndexedDB, with one Web Lock per account |
| [`theme`](crates/theme/src/lib.rs) | Ember Loam as CSS, from `aulora-tokens` |
| [`bundle`](crates/bundle/src/main.rs) | Assembles the pages, the service worker and `headers.json`, which says what a server sends with each file |
| [`apps/guest`](apps/guest/src/lib.rs) | The guest page. A separate program: no member cookie, no stored data, none of the client |
| [`fake`](crates/fake/src/main.rs), [`harness`](crates/harness/src/lib.rs) | For browser tests only |

`./build.sh <client package>` writes `dist/`. The browser tests are in [`platform.spec.mjs`](tests/platform.spec.mjs).
