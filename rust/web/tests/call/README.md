# The trial of the call engine

[`trial.mjs`](trial.mjs) plays people in real browsers, each with an [engine](../../crates/call/src/lib.rs) of
their own, against the LiveKit and the coturn of a deployment. [`stage.mjs`](stage.mjs) starts those two, hands
out grants and breaks things on demand. It runs only in CI, in
[`rust-web-call.yml`](../../../../.github/workflows/rust-web-call.yml), because it needs to block the network.

- **Safari is Safari,** driven through WebDriver on a Mac. Playwright's WebKit is another browser.
- **The relay is coturn,** as the installer sets it up. LiveKit has a relay of its own, which 2.0 doesn't use:
  Chromium got an address from it, but LiveKit's checks to that address were never answered.
- **Limits:** 90 seconds for a scenario, 45 for an answer of a page. After 22 minutes no new scenario begins, so
  there is always a table. A scenario that reaches its limit fails, isn't tried again, and says what it waited for.
- **Firefox alone has two jobs,** each with every second scenario (`HALF`), because it is the slowest.
- **The driver is watched** by [a thread of its own](watch.mjs). If it stands still for 45 seconds, or a round isn't
  over after 5 minutes, the thread names the scenario, says what the computer did, and ends the job.
- **The same reason five times** in a row, over whole scenarios, ends a job. The table names what wasn't tried.
- **Pictures are drawn,** in a colour for each person. Where a browser can't do that, as Safari may on a Mac
  without graphics hardware, it sends those of its own false camera, and the table says that they aren't told
  apart.
- **Tried by hand:** the pickers for a shared screen in Safari and Firefox. No driver can choose in them.
- **`firefox-share` and `chromium-share`** measure a shared screen over 16 seconds: its size, pictures and bits at
  both ends, with each thing taken away that the engine does for it, and with LiveKit's own client. They decide
  nothing and don't fail, and the report names what couldn't be measured. A drawn picture is a camera for
  Firefox, and the real picker's isn't, so ours is the harder case.
- **The codecs of a shared screen** are measured there too: small text at 15 pictures a second and a film at 30, in
  VP8 and in VP9. Each picture carries its number, so the page that sees it draws it again and says how far off the
  one that arrived is. The engine shares in VP9 only in Chromium, so Firefox passes for one here.
- **VP9 in a pair of browsers** always comes from Chromium, so the other one has to show it.
- **One address for LiveKit.** With several, it keeps one by chance at each start, and a relay may then drop its
  packets. `livekit.yaml` says more.
- **A covered room** is a drawn person before a green wall. From the first picture on, nobody may see green.
  Where a browser can't draw even a single colour, nobody may get a picture at all. Everywhere else it has to work,
  and a failure says what the thread complained about.
- **The colours of a covered camera** are read byte by byte where they arrive, as our apps read them: BT.601 with
  light from 16 to 235. Only Chromium lets a page do that, so it is the one that watches in a pair of browsers. The
  thread's own frames are read before they leave as well.
- **Finding a person in a picture** is timed at the start of the jobs with one browser, with SIMD and without. It
  decides nothing. The masks themselves are held to MediaPipe's in `rust/crates/person`.
