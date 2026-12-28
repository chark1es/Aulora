# The trial of the call engine

[`trial.mjs`](trial.mjs) plays people in real browsers, each with an [engine](../../crates/call/src/lib.rs) of
their own, against the LiveKit and the coturn of a deployment. [`stage.mjs`](stage.mjs) starts those two, hands
out grants and breaks things on demand. It runs only in CI, in
[`rust-web-call.yml`](../../../../.github/workflows/rust-web-call.yml), because it needs to block the network.

- **Safari is Safari,** driven through WebDriver on a Mac. Playwright's WebKit is another browser.
- **The relay is coturn,** as the installer sets it up. LiveKit has a relay of its own, which 2.0 doesn't use:
  Chromium got an address from it, but LiveKit's checks to that address were never answered.
- **Limits:** 90 seconds for a scenario, 45 for an answer of a page. After 22 minutes no new scenario begins, so
  there is always a table.
- **The same reason five times** in a row, over whole scenarios, ends a job. The table names what wasn't tried.
- **Pictures are drawn,** in a colour for each person. Where a browser can't do that, as Safari may on a Mac
  without graphics hardware, it sends those of its own false camera, and the table says that they aren't told
  apart.
- **Tried by hand:** the pickers for a shared screen in Safari and Firefox. No driver can choose in them.
- **`firefox-relay` and `chromium-relay`** only find out which way through a relay each takes. They decide nothing,
  and leave every packet between browser, relay and LiveKit in `packets.txt`, without its content. What Firefox says
  about its candidates is in `errors.log`.
