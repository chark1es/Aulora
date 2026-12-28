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
