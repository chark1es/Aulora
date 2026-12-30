// Being in a call, with an engine and a server that the test plays: joining,
// ringing, the bar, and everything that ends a call. Sound itself is tried in
// tests/call.
import { tooWide } from "./pages.mjs";
import { expect, phone, start, test } from "./support.mjs";

const heading = (page) =>
  page.locator("[data-view]:not([inert])").getByRole("heading", { level: 1 });
const bar = (page) => page.getByRole("region", { name: "Call", exact: true });
const strip = (page) => page.getByRole("region", { name: "Call of this channel" });
const button = (page, name) => page.getByRole("button", { name, exact: true });
/** It is sent. Until then the button is pressed too, so that one can take it back, and busy. */
const isOn = async (camera) => {
  await expect(camera).toHaveAttribute("aria-pressed", "true");
  await expect(camera).toHaveAttribute("aria-busy", "false");
};

const everything = { speak: true, camera: true, share: true };
const person = (user, generation, more = {}) => ({
  user,
  generation,
  identity: `${user}#${generation}`,
  guest: null,
  joinedAt: 0,
  media: { muted: false, deafened: false, camera: false, sharing: false },
  silenced: false,
  client: null,
  rights: null,
  ...more,
});
/** The row of whoever is signed in. */
const eli = (generation, more = {}) =>
  person("eli", generation, { client: "tab", rights: everything, ...more });

/** The calls that the server has, and everything that changes about them. */
class Calls {
  constructor(server, rust) {
    Object.assign(this, { server, rust, version: 0 });
  }

  call(participants, more = {}) {
    this.version += 1;
    return {
      id: "call",
      channel: "porch",
      kind: "voice",
      status: "active",
      initiator: "mira",
      version: this.version,
      room: 1,
      startedAt: Date.now() - 65_000,
      ringing: [],
      sharer: null,
      participants,
      aloneDeadline: null,
      aloneTimeoutSeconds: null,
      endedBecause: null,
      transcript: null,
      putOut: null,
      report: false,
      serverNow: Date.now(),
      ...more,
    };
  }

  async list(...calls) {
    const all = { available: true, calls };
    await this.server("play", { stream: "calls", snapshot: all, kind: "calls", data: all });
  }

  async change(call) {
    const all = { available: true, calls: [call] };
    const data = { id: call.id, call };
    await this.server("play", { stream: "calls", snapshot: all, kind: "call", data });
  }

  answer(name, output, more = {}) {
    return this.server("answer", { name, output, ...more });
  }

  /** What was sent, by name, with its arguments. */
  async sent(name) {
    this.log = [...(this.log ?? []), ...(await this.server("log")).log];
    return this.log
      .map(({ frame }) => frame)
      .filter((frame) => frame?.type === "command" && frame.name === name)
      .map((frame) => frame.args);
  }

  /** Everything that each line was told so far. */
  async heard() {
    const news = await this.rust("engine_heard");
    this.told ??= [];
    news.forEach((line, at) => (this.told[at] = [...(this.told[at] ?? []), ...line]));
    return this.told;
  }

  /** Of that, what is about the camera and the screen. */
  async pictures(line = 0) {
    const about = (await this.heard())[line] ?? [];
    return about.filter(([what]) => ["camera", "covered", "share", "stop"].includes(what));
  }

  /** The size in which a picture was last asked for, or nothing. */
  async size(who, what = "camera", line = 0) {
    const about = (await this.heard())[line].filter(
      ([name, whose, source]) => ["show", "hide"].includes(name) && whose === who && source === what,
    );
    const last = about.at(-1);
    return last?.[0] === "show" ? last.slice(3) : null;
  }

  says(line, what, who = "") {
    return this.rust("engine_says", line, what, who);
  }
}

test.beforeEach(async ({ server }) => {
  await server("sign-in");
});

const seated = (generation = 7) => [person("mira", 1), eli(generation)];

/** The way into this room of the call. */
const grant = (room) => ({
  type: "grant",
  grant: {
    url: "wss://localhost/livekit",
    token: "fixture-token",
    generation: 7,
    room,
    expiresAt: 0,
    serverNow: 0,
    rights: everything,
  },
});

/** Opens the voice channel with Mira in it. */
async function arrive(page, server, rust, site = "/") {
  const calls = new Calls(server, rust);
  await calls.list(calls.call([person("mira", 1)]));
  for (const name of ["calls.set_media", "calls.stay", "calls.report"]) {
    await calls.answer(name, "held");
  }
  for (const name of ["calls.leave", "calls.decline"]) await calls.answer(name, null);
  await calls.answer("calls.relay", null);
  await calls.answer("calls.share", "shares");
  await calls.answer("calls.grant", grant(1));
  await start(page, `${site}chat/porch`);
  await expect(strip(page)).toBeVisible();
  return calls;
}

/** Clicks Join, and has the server and LiveKit agree. */
async function join(page, calls, line = 0, more = {}) {
  await calls.answer("calls.start", {
    type: "joined",
    call: calls.call(seated(), more),
    generation: 7,
    created: false,
  });
  await strip(page).getByRole("button", { name: "Join" }).click();
  await expect(bar(page)).toBeVisible();
  await calls.says(line, "connected");
  await expect(bar(page)).toContainText("Porch");
}

test("a voice channel shows who is there, and joining leads to the bar", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await expect(strip(page)).toContainText("Mira Solen is in the call.");
  await join(page, calls);
  await expect(strip(page)).toHaveCount(0);
  // The button that was clicked is gone, and the keyboard goes on in the bar.
  await expect(button(page, "Mute")).toBeFocused();
  await expect(bar(page)).toContainText(/1:\d\d/);
  const [start] = await calls.sent("calls.start");
  expect(start).toMatchObject({ channel: "porch", kind: "voice", takeover: false });
  expect((await calls.heard())[0]).toEqual([
    ["join"],
    ["mute", "microphone", false],
    ["deafen", false],
    ["allow", ["mira#1"]],
    ["microphone"],
  ]);
  // Every connection asks for a grant of its own.
  await calls.says(0, "grant");
  await expect
    .poll(async () => (await calls.heard())[0].at(-1))
    .toEqual(["grant", "wss://localhost/livekit", "fixture-token", 0]);
});

test("a call fits a narrow page, and text of twice the size", async ({ page, server, rust }) => {
  const VIEW = "[data-view]:not([inert])";
  const own = page.viewportSize();
  const large = (on) =>
    page.evaluate((size) => (document.documentElement.style.fontSize = size), on ? "200%" : "");
  /** Nothing sticks out of it, and it doesn't stick out of the page. */
  const fits = async (one, selector, name) => {
    expect.soft(await tooWide(page, selector), name).toEqual([]);
    const box = await one.boundingBox();
    expect.soft(box.x + box.width, name).toBeLessThanOrEqual(page.viewportSize().width + 1);
  };
  const look = async (one, selector, name) => {
    await page.setViewportSize({ width: 320, height: 640 });
    await fits(one, selector, `${name}, 320 pixels wide`);
    // A small phone. The minimum widths grow with the text, and the page doesn't.
    await large(true);
    await page.setViewportSize({ width: 360, height: 740 });
    await fits(one, selector, `${name}, text at 200% on a small phone`);
    await page.setViewportSize(own);
    await large(false);
  };
  const calls = await arrive(page, server, rust);
  await look(strip(page), ".call-strip", "the way in");
  await join(page, calls);
  await look(bar(page), ".call-bar", "the bar");
  // The page of the call, as wide as any other page has to be.
  await bar(page).getByRole("link", { name: "Porch" }).click();
  await expect(page.getByRole("region", { name: "Stage" })).toBeVisible();
  await page.setViewportSize({ width: 320, height: 640 });
  expect.soft(await tooWide(page, VIEW), "the stage, 320 pixels wide").toEqual([]);
  await page.setViewportSize(own);
  await large(true);
  expect.soft(await tooWide(page, VIEW), "the stage, text at 200%").toEqual([]);
});

test("the call goes on while the reader moves through the client", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await page.getByRole("link", { name: /^Notes/ }).click();
  await expect(heading(page)).toHaveText("Notes");
  await expect(bar(page)).toBeVisible();
  await calls.says(0, "loud", "mira#1");
  await expect(bar(page)).toContainText("Mira Solen speaking");
  await calls.says(0, "silent", "mira#1");
  await expect(bar(page)).not.toContainText("speaking");
  // Back to the call.
  await bar(page).getByRole("link", { name: "Porch" }).click();
  await expect(heading(page)).toHaveText("Porch");
  const people = page.getByRole("list", { name: "In the call" }).getByRole("listitem");
  await expect(people).toHaveText([/Mira Solen/, /Eli Rowan \(you\)/]);
  await calls.change(
    calls.call([person("mira", 1, { silenced: true }), eli(7), person("x", 2, { guest: "Ada" })]),
  );
  await expect(people).toHaveText([/Mira Solen.*Muted by a moderator/, /you/, /Ada \(guest\)/]);
  await button(page, "Leave").click();
  await expect(bar(page)).toHaveCount(0);
  await expect.poll(() => calls.sent("calls.leave")).toEqual([{ call: "call", generation: 7 }]);
  expect((await calls.heard())[0].at(-1)).toEqual(["leave"]);
});

test("mute and deafen reach the engine and the others", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const [mute, deafen] = [button(page, "Mute"), button(page, "Deafen")];
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await mute.press("Enter");
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  expect((await calls.heard())[0]).toContainEqual(["mute", "microphone", true]);
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ muted: true, deafened: false });
  await mute.click();
  await deafen.click();
  // Whoever hears nothing says nothing either.
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ muted: true, deafened: true });
  // Whoever speaks again hears again.
  await mute.click();
  await expect(deafen).toHaveAttribute("aria-pressed", "false");
  expect((await calls.heard())[0].slice(-2)).toEqual([
    ["mute", "microphone", false],
    ["deafen", false],
  ]);
});

test("a refused microphone is explained, and the call goes on without it", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await rust("engine_microphone", "NotAllowedError");
  await join(page, calls);
  const problem = page.getByRole("alert").filter({ hasText: "Nobody hears you" });
  await expect(problem).toContainText("doesn't let Aulora use the microphone");
  await rust("engine_microphone", "");
  await problem.getByRole("button", { name: "Try again" }).click();
  await expect(problem).toHaveCount(0);
  // Pulled out in the middle.
  await calls.says(0, "unplugged");
  await expect(problem).toContainText("the microphone was disconnected");
  await problem.getByRole("button", { name: "Use another one" }).click();
  await expect(problem).toHaveCount(0);
  const opened = (await calls.heard())[0].filter(([what]) => what === "microphone");
  expect(opened).toHaveLength(3);
});

test("the camera goes on and off, and moves to a new room", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await camera.press("Enter");
  await isOn(camera);
  expect(await calls.pictures()).toEqual([["camera", 1280, 720]]);
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ camera: true, muted: false });
  await calls.change(calls.call(seated(), { room: 2 }));
  await expect.poll(() => calls.pictures(1)).toEqual([["camera", 1280, 720]]);
  await calls.says(1, "connected");
  await isOn(camera);
  await camera.click();
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  expect((await calls.pictures(1)).at(-1)).toEqual(["stop", "camera"]);
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ camera: false });
});

test("a message covers none of the buttons of a call", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await button(page, "Camera").press("Enter");
  const message = page.getByText(/^Others see your room/);
  await expect(message).toBeVisible();
  const box = page.getByRole("region", { name: "Call controls" });
  const all = await bar(page).or(box).getByRole("button").all();
  expect(all.length).toBeGreaterThan(4);
  // It looks whether a click would reach the button, and doesn't click.
  for (const one of all) await one.click({ trial: true, timeout: 5_000 });
  await expect(message).toBeVisible();
  // It stays until it was read.
  await button(page, "Dismiss").click();
  await expect(message).toHaveCount(0);
});

/** The stage of the call, with its people in their order. */
async function onStage(page, calls) {
  await join(page, calls);
  await bar(page).getByRole("link", { name: "Porch" }).click();
  const stage = page.getByRole("region", { name: "Stage" });
  await expect(stage).toBeVisible();
  // Not over it, or everything holds still.
  await page.mouse.move(0, 0);
  return { stage, tiles: stage.getByRole("listitem") };
}

test("the stage shows who is there, who speaks and their pictures", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  const { stage, tiles } = await onStage(page, calls);
  await expect(tiles).toHaveText([/Mira Solen/, /Eli Rowan \(you\)/]);
  await expect(stage).toContainText("2 people");
  // Asked for in the size that it has on the screen.
  const box = await tiles.first().boundingBox();
  const ratio = await page.evaluate(() => window.devicePixelRatio);
  await expect
    .poll(async () => {
      const [width] = (await calls.size("mira#1")) ?? [0];
      return Math.abs(width - box.width * ratio) < 16 * ratio;
    })
    .toBe(true);
  expect(await calls.size("eli#7")).toBeNull();
  // Whoever speaks stays in their place.
  await calls.says(0, "loud", "eli#7");
  await expect(tiles).toHaveText([/Mira Solen/, /Eli Rowan \(you\).*Speaking/]);
  await calls.says(0, "silent", "eli#7");
  await calls.says(0, "poor", "mira#1");
  await expect(tiles.first()).toContainText("Poor connection");
  await calls.says(0, "good", "mira#1");
  await expect(tiles.first()).not.toContainText("Poor connection");
  // Playwright's WebKit is built without pictures of a call.
  if (await page.evaluate(() => "MediaStream" in window)) {
    await expect(tiles.locator("video")).toHaveCount(0);
    await calls.says(0, "picture", "mira#1");
    await calls.says(0, "own picture");
    await expect(tiles.nth(0).locator("video")).toHaveCount(1);
    await expect(tiles.nth(1).locator("video.mirror")).toHaveCount(1);
    await calls.says(0, "no picture", "mira#1");
    await expect(tiles.nth(0).locator("video")).toHaveCount(0);
  }
  // Nobody pays for pictures that nobody sees.
  await page.goBack();
  await expect.poll(async () => (await calls.size("mira#1")) ?? [0, 0]).toEqual([0, 0]);
});

test("a shared screen goes in front, and one can put somebody there", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  const { tiles } = await onStage(page, calls);
  const front = page.locator(".seat.front");
  await expect(front).toHaveCount(0);
  await calls.change(calls.call(seated(), { sharer: "mira" }));
  await expect(tiles).toHaveText([/Mira Solen's screen/, /Mira Solen/, /Eli Rowan/]);
  await expect(front).toHaveText(/Mira Solen's screen/);
  const put = tiles.nth(1).getByRole("button", { name: "Put in front" });
  await put.press("Enter");
  await expect(put).toHaveAttribute("aria-pressed", "true");
  await expect(front).toHaveText(/Mira Solen(?!'s)/);
  await expect(put).toBeFocused();
  await put.press("Enter");
  await expect(front).toHaveText(/Mira Solen's screen/);
  // Its sound goes on elsewhere in the app.
  await page.goBack();
  await expect.poll(() => calls.size("mira#1", "share")).toEqual([0, 0]);
  await calls.change(calls.call(seated()));
  await expect.poll(() => calls.size("mira#1", "share")).toBeNull();
});

test("nothing on the stage moves under the pointer", async ({ page, server, rust }, { project }) => {
  test.skip(Boolean(project.use.hasTouch), "a finger is over nothing");
  const calls = await arrive(page, server, rust);
  const { stage, tiles } = await onStage(page, calls);
  // What a browser says when the stage is drawn under a mouse at rest. That holds nothing.
  await stage.getByRole("list").dispatchEvent("pointerenter", { pointerType: "mouse" });
  await calls.change(calls.call(seated(), { sharer: "mira" }));
  await expect(tiles).toHaveText([/Mira Solen's screen/, /Mira Solen/, /Eli Rowan/]);
  await calls.change(calls.call(seated()));
  await expect(tiles).toHaveText([/Mira Solen/, /Eli Rowan/]);
  await tiles.nth(1).hover();
  const before = await tiles.nth(1).boundingBox();
  await calls.change(
    calls.call([eli(7), person("theo", 9)], { sharer: "theo" }),
  );
  await expect(tiles).toHaveText([/Mira Solen.*Left the call/, /Eli Rowan/]);
  expect(await tiles.nth(1).boundingBox()).toEqual(before);
  await expect(stage.getByRole("button", { name: "Show who and what is new" })).toBeVisible();
  await page.mouse.move(0, 0);
  await expect(tiles).toHaveText([/Theo Park's screen/, /Eli Rowan/, /Theo Park/]);
  await expect(stage.getByRole("button", { name: "Show who and what is new" })).toHaveCount(0);
});

test("a camera that can't be used is explained, and can be done without", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await rust("engine_picture", "NotReadableError");
  const camera = button(page, "Camera");
  await camera.click();
  const problem = page.getByRole("alert").filter({ hasText: "Nobody sees you" });
  await expect(problem).toContainText("Another program may have it");
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await rust("engine_picture", "");
  await problem.getByRole("button", { name: "Try again" }).click();
  await expect(problem).toHaveCount(0);
  await isOn(camera);
  // Pulled out in the middle.
  await calls.says(0, "camera unplugged");
  await expect(problem).toContainText("the camera was disconnected");
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await problem.getByRole("button", { name: "Dismiss" }).click();
  await expect(problem).toHaveCount(0);
});

test("whoever's camera sends no picture is told", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await button(page, "Camera").click();
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "true");
  await calls.says(0, "camera still");
  const problem = page
    .getByRole("alert")
    .filter({ hasText: "Your camera sends no picture. Choose another one or turn it off and on." });
  await expect(problem).toBeVisible();
  // Pictures came after all.
  await calls.says(0, "camera on");
  await expect(problem).toHaveCount(0);
  const opened = ["camera", 1280, 720];
  const all = [opened];
  for (const name of ["Turn it off and on", "Use another one"]) {
    await calls.says(0, "camera still");
    await problem.getByRole("button", { name }).click();
    await expect(problem).toHaveCount(0);
    all.push(["stop", "camera"], opened);
    await expect.poll(() => calls.pictures()).toEqual(all);
    await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "true");
  }
});

test("a screen is shared until somebody else shares or the browser ends it", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const share = button(page, "Share screen");
  // Phones can't, and neither can Playwright's WebKit.
  const can = await page.evaluate(() => Boolean(navigator.mediaDevices?.getDisplayMedia));
  await expect(share).toHaveCount(can ? 1 : 0);
  if (!can) return;
  // Whoever closes the browser's picker knows that nothing is shared.
  await rust("engine_picture", "NotAllowedError");
  await share.click();
  await expect.poll(() => calls.pictures()).toEqual([["share", 15]]);
  await expect(share).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByRole("alert").filter({ hasText: "Your screen" })).toHaveCount(0);
  await rust("engine_picture", "");
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  const last = async () => (await calls.sent("calls.share")).at(-1);
  await expect.poll(last).toMatchObject({ share: "share-1", on: true });
  await calls.says(0, "share ended");
  await expect(share).toHaveAttribute("aria-pressed", "false");
  await expect.poll(last).toMatchObject({ share: "share-1", on: false });
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  await expect.poll(last).toMatchObject({ share: "share-2", on: true });
  // Nothing about the microphone says anything about the share, or it would take the screen back
  // from whoever has it by then.
  await button(page, "Mute").click();
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ muted: true });
  expect(await calls.sent("calls.share")).toHaveLength(3);
  // Mira was faster than any news of it. Only the name says that the server had taken it.
  await calls.change(calls.call(seated(), { sharer: "mira" }));
  await expect(share).toHaveAttribute("aria-pressed", "true");
  const known = [person("mira", 1), eli(7, { share: "share-2" })];
  await calls.change(calls.call(known, { sharer: "mira" }));
  await expect(share).toHaveAttribute("aria-pressed", "false");
  expect((await calls.pictures()).at(-1)).toEqual(["stop", "share"]);
  // The answer alone can say that it is over, before any news.
  await calls.answer("calls.share", "over");
  await share.click();
  await expect.poll(last).toMatchObject({ share: "share-3", on: true });
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["stop", "share"]);
  await expect(share).toHaveAttribute("aria-pressed", "false");
  await calls.answer("calls.share", "shares");
  // A new connection needs a new click.
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  await calls.change(calls.call(seated(), { room: 2 }));
  await button(page, "Share again").click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  expect((await calls.pictures(1)).at(-1)).toEqual(["share", 15]);
});

test("a share that the server puts off is over once it is stopped", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const can = await page.evaluate(() => Boolean(navigator.mediaDevices?.getDisplayMedia));
  if (!can) return;
  const share = button(page, "Share screen");
  const said = async () => (await calls.sent("calls.share")).map(({ on }) => on);
  await calls.server("answer", {
    name: "calls.share",
    failure: { code: "unavailable", message: "Busy.", retryAfterMs: 4_000 },
    once: true,
  });
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  await expect.poll(said).toEqual([true]);
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "false");
  // The start is sent again, and only then the end. The other way round everybody would go on
  // seeing it.
  await expect.poll(said, { timeout: 15_000 }).toEqual([true, true, false]);
});

test("whoever stops sharing isn't told of each try to say so", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const can = await page.evaluate(() => Boolean(navigator.mediaDevices?.getDisplayMedia));
  if (!can) return;
  const share = button(page, "Share screen");
  const said = async () => (await calls.sent("calls.share")).map(({ on }) => on);
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "true");
  await expect.poll(said).toEqual([true]);
  // The connection doesn't send this one again by itself.
  const failure = { code: "expired", message: "Too old to send." };
  await calls.server("answer", { name: "calls.share", failure, once: true });
  await share.click();
  await expect(share).toHaveAttribute("aria-pressed", "false");
  await expect.poll(said, { timeout: 15_000 }).toEqual([true, false, false]);
  await expect(page.getByText(failure.message)).toHaveCount(0);
});

test("without the right to a camera or a share there is no button", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await expect(button(page, "Camera")).toBeVisible();
  const rights = { speak: true, camera: false, share: false };
  await calls.change(calls.call([person("mira", 1), eli(7, { rights })]));
  await expect(button(page, "Camera")).toHaveCount(0);
  await expect(button(page, "Share screen")).toHaveCount(0);
  await expect(button(page, "Mute")).toBeVisible();
});

test("a browser that plays nothing yet asks for a click", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.says(0, "blocked");
  await button(page, "Play the call").click();
  await expect(button(page, "Play the call")).toHaveCount(0);
  expect((await calls.heard())[0].at(-1)).toEqual(["listen"]);
});

test("a computer without a sound output is told about it", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.says(0, "nothing");
  const problem = page.getByRole("alert").filter({ hasText: "You hear nothing" });
  await expect(problem).toContainText("Check that speakers or headphones are connected");
  await problem.getByRole("button", { name: "Try again" }).click();
  expect((await calls.heard())[0].at(-1)).toEqual(["listen"]);
  // It goes by itself too, once there is one.
  await calls.says(0, "nothing");
  await expect(problem).toBeVisible();
  await calls.says(0, "plays");
  await expect(problem).toHaveCount(0);
  await expect(bar(page)).toBeVisible();
});

test("nobody gets a seat before the engine is here", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await rust("engine_missing", true);
  await strip(page).getByRole("button", { name: "Join" }).click();
  await expect(page.getByText("The part of Aulora for calls couldn't be loaded.")).toBeVisible();
  expect(await calls.sent("calls.start")).toEqual([]);
  await rust("engine_missing", false);
  await join(page, calls);
});

test("a call on another device moves here only after a question", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await calls.answer("calls.start", { type: "elsewhere", call: "call", channel: "porch" });
  await strip(page).getByRole("button", { name: "Join" }).click();
  const dialog = page.getByRole("dialog", { name: "Move the call here?" });
  await expect(dialog).toContainText("You're in a call in Porch on another device");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  expect(await calls.sent("calls.start")).toHaveLength(1);
  await strip(page).getByRole("button", { name: "Join" }).click();
  await expect(dialog).toBeVisible();
  await calls.answer("calls.start", {
    type: "joined",
    call: calls.call(seated()),
    generation: 7,
    created: false,
  });
  await dialog.getByRole("button", { name: "Move it here" }).click();
  await expect(bar(page)).toBeVisible();
  expect((await calls.sent("calls.start")).map((one) => one.takeover)).toEqual([
    false,
    false,
    true,
  ]);
});

test("it rings above every view, and stops for a no", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await page.getByRole("link", { name: /^Notes/ }).click();
  await expect(heading(page)).toBeFocused();
  const ringing = (id) =>
    calls.call([person("mira", 1)], {
      id,
      channel: "mira",
      status: "ringing",
      ringing: ["eli"],
      startedAt: Date.now(),
    });
  await calls.change(ringing("first"));
  const card = page.getByRole("region", { name: "Incoming call" });
  // The sound comes from the notices, which the demo doesn't have.
  await expect(card).toContainText("Mira Solen is calling.");
  await expect(card.getByRole("button", { name: "Answer" })).toBeVisible();
  await expect(card.getByRole("button", { name: "Decline" })).toBeVisible();
  // They are unseen anyway, unless they chose something else.
  await expect(card.getByRole("button")).toHaveCount(2);
  await expect(heading(page)).toBeFocused();
  await card.getByRole("button", { name: "Decline" }).click();
  await expect(card).toHaveCount(0);
  await expect.poll(() => calls.sent("calls.decline")).toEqual([{ call: "first" }]);
  // The next one is answered.
  await calls.change(ringing("second"));
  await calls.answer("calls.join", {
    type: "joined",
    call: { ...calls.call(seated()), id: "second", channel: "mira" },
    generation: 7,
    created: false,
  });
  await card.getByRole("button", { name: "Answer" }).click();
  await expect(card).toHaveCount(0);
  await expect(bar(page)).toContainText("Mira Solen");
  expect((await calls.sent("calls.join"))[0]).toMatchObject({ call: "second" });
});

test("the reader learns why a call is over", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  const status = page.getByRole("status");
  let line = 0;
  for (const [call, text] of [
    [
      () => calls.call([person("mira", 1)], { putOut: { because: "removed", ask: ["mira"] } }),
      "You were removed from the call. Mira Solen can let you in again.",
    ],
    [
      () => calls.call([], { status: "ended", endedBecause: "alone", aloneTimeoutSeconds: 300 }),
      "The call has ended, because you were alone in it for 5 minutes.",
    ],
    [() => calls.call([person("mira", 1), eli(8)]), "You're in the call on another device now."],
  ]) {
    await join(page, calls, line);
    line += 1;
    await calls.change(call());
    await expect(status.filter({ hasText: text })).toBeVisible();
    await expect(bar(page)).toHaveCount(0);
    expect((await calls.heard())[line - 1].at(-1)).toEqual(["leave"]);
    await button(page, "Dismiss").first().click();
    await calls.change(calls.call([person("mira", 1)]));
  }
});

test("a lost connection is repaired, and given up with a way back", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  // The seat as the server has it: it names the client that took it.
  const [{ client }] = await calls.sent("calls.start");
  await calls.change(calls.call([person("mira", 1), eli(7, { client })]));
  await calls.says(0, "resuming");
  await expect(bar(page)).toContainText("Reconnecting…");
  await calls.says(0, "connected");
  await expect(bar(page)).not.toContainText("Reconnecting…");
  // LiveKit closed the room, and the server still has the seat.
  await calls.says(0, "closed");
  await expect.poll(async () => (await calls.heard()).length).toBe(2);
  await calls.says(1, "connected");
  await expect(bar(page)).not.toContainText("Reconnecting…");
  await calls.says(1, "lost");
  await expect(page.getByText("The connection to the call was lost.")).toBeVisible();
  await expect.poll(() => calls.sent("calls.leave")).toHaveLength(1);
  await calls.answer("calls.join", {
    type: "joined",
    call: calls.call(seated(9)),
    generation: 9,
    created: false,
  });
  // The list still has the old seat. It isn't another device, so nothing is asked.
  await button(page, "Join again").click();
  await expect(bar(page)).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const again = await calls.sent("calls.join");
  expect(again).toMatchObject([{ call: "call", client, takeover: false }]);
});

test("the old room is left before anything of the new one", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.change(calls.call(seated(), { room: 2 }));
  // Not only once the new one works: somebody can be left behind there.
  await expect.poll(async () => (await calls.heard())[0].at(-1)).toEqual(["leave"]);
  await expect.poll(async () => (await calls.heard()).length).toBe(2);
  await expect(bar(page)).toContainText("Reconnecting");
  // The new one has everything that the first one got, with a microphone of its own.
  const same = [
    ["join"],
    ["mute", "microphone", false],
    ["deafen", false],
    ["allow", ["mira#1"]],
    ["microphone"],
  ];
  await expect.poll(async () => (await calls.heard())[1]).toEqual(same);
  await calls.says(1, "connected");
  await expect(bar(page)).not.toContainText("Reconnecting");
  // A grant that still leads to the old room isn't used.
  await calls.says(1, "grant");
  await page.waitForTimeout(500);
  expect((await calls.heard())[1].map(([what]) => what)).not.toContain("grant");
});

test("a grant for a new room ends the old line before anything else", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  // LiveKit's line for words is gone, and sound still goes out. The call has moved, and the list
  // hasn't said so.
  await calls.says(0, "resuming");
  let relays = 0;
  await page.route("**/v2/query/calls.relay", (route) => {
    relays += 1;
    return route.continue();
  });
  await calls.answer("calls.grant", grant(2));
  await calls.says(0, "grant");
  await expect.poll(async () => (await calls.heard())[0].at(-1)).toEqual(["leave"]);
  expect(relays, "something else was waited for first").toBe(0);
  expect((await calls.heard())[0].map(([what]) => what)).not.toContain("grant");
  // The next line gets a grant of its own, and the list is no news then.
  await expect.poll(async () => (await calls.heard()).length).toBe(2);
  await calls.says(1, "grant");
  await expect
    .poll(async () => (await calls.heard())[1].at(-1))
    .toEqual(["grant", "wss://localhost/livekit", "fixture-token", 0]);
  await calls.says(1, "connected");
  await calls.change(calls.call(seated(), { room: 2 }));
  await expect(bar(page)).not.toContainText("Reconnecting");
  expect(await calls.heard()).toHaveLength(2);
});

test("everyone knows what a share may be sent in", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  // This browser says what it can show, and the server what they all can.
  const [{ decodes }] = await calls.sent("calls.start");
  // Playwright's WebKit is built without calls, and says so with an empty list.
  const calling = await page.evaluate(() => "RTCRtpReceiver" in window);
  expect(decodes.includes("vp8")).toBe(calling);
  expect(decodes.every((codec) => ["vp8", "vp9", "av1"].includes(codec))).toBe(true);
  const told = async () =>
    (await calls.heard())[0].filter(([what]) => what === "codecs").map(([, codecs]) => codecs);
  // A line begins with VP8 alone, so there is nothing to say about that.
  expect(await told()).toEqual([]);
  await calls.change(calls.call(seated(), { codecs: ["vp8", "vp9"] }));
  await expect.poll(told).toEqual([["vp8", "vp9"]]);
  // Somebody comes who can only show VP8.
  await calls.change(calls.call([...seated(), person("theo", 8)], { codecs: ["vp8"] }));
  await expect.poll(told).toEqual([["vp8", "vp9"], ["vp8"]]);
});

/** Whether the microphone was quiet, each time that the engine was told. */
const quiet = async (calls) =>
  (await calls.heard())[0].filter(([what]) => what === "mute").map(([, , muted]) => muted);

test("whoever enters a call that is being transcribed is told before any sound leaves", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  const began = Date.now();
  await join(page, calls, 0, { transcript: "t" });
  await expect(bar(page)).toContainText("Being transcribed");
  expect((await quiet(calls))[0]).toBe(true);
  await expect.poll(async () => (await quiet(calls)).at(-1)).toBe(false);
  expect(Date.now() - began).toBeGreaterThanOrEqual(2_900);
});

test("a notice that nobody can see doesn't count", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  // As if another tab were in front.
  const hide = (hidden) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    }, hidden);
  await hide(true);
  await join(page, calls, 0, { transcript: "t" });
  await page.waitForTimeout(4_500);
  expect((await quiet(calls)).at(-1)).toBe(true);
  const seen = Date.now();
  await hide(false);
  await expect.poll(async () => (await quiet(calls)).at(-1)).toBe(false);
  expect(Date.now() - seen).toBeGreaterThanOrEqual(2_900);
});

// What the transcriber gets is another stream, which waits for the notice by itself.
test("a call goes on when a transcript starts in the middle", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.change(calls.call(seated(), { transcript: "t" }));
  await expect(bar(page)).toContainText("Being transcribed");
  expect(await quiet(calls)).not.toContain(true);
});

test("the transcript of a call is a click away, during the call and after it", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls, 0, { transcript: "t" });
  const link = bar(page).getByRole("link", { name: "Open the transcript" });
  await expect(link).toHaveAttribute("href", "/transcripts/t");
  // Somebody stops it. What was written stays.
  await calls.change(calls.call(seated()));
  await expect(bar(page)).not.toContainText("Being transcribed");
  await expect(link).toBeVisible();
  await calls.change(calls.call([], { status: "ended", endedBecause: "finished" }));
  const last = page.getByRole("region", { name: "Last call" });
  await expect(last).toContainText("Your last call was transcribed.");
  await expect(bar(page)).toHaveCount(0);
  await button(last, "Open the transcript").click();
  await expect(page).toHaveURL(/\/transcripts\/t$/);
  await expect(last).toHaveCount(0);
});

/** In a call with a transcript, speaking without a pause. */
async function dictate(page, server, rust) {
  const calls = await arrive(page, server, rust);
  await calls.answer("transcripts.ticket", { token: "fixture-voice", expiresAt: 0 });
  await calls.answer("transcripts.opt_out", null);
  await join(page, calls, 0, { transcript: "t" });
  // Playwright's WebKit on Linux is built without streams.
  const able = await page.evaluate(() => "MediaStream" in window && "AudioWorkletNode" in window);
  test.skip(!able, "this browser has no sound to read");
  await calls.says(0, "voice");
  return calls;
}
const speech = (page) => page.getByRole("status").filter({ hasText: "What you say is written" });

test("a voice goes to the transcriber once the notice has stood, and never while muted", async ({
  page,
  server,
  rust,
}) => {
  await dictate(page, server, rust);
  await expect(speech(page)).toBeVisible();
  expect(await server("transcriber")).toMatchObject({ tickets: [], frames: 0 });
  await expect.poll(async () => (await server("transcriber")).loud).toBeGreaterThan(5);
  await expect(speech(page)).toHaveCount(0);
  await button(page, "Mute").click();
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
  // What was on its way is there by then.
  await page.waitForTimeout(300);
  const { frames } = await server("transcriber");
  await page.waitForTimeout(700);
  expect((await server("transcriber")).frames).toBe(frames);
  await button(page, "Mute").click();
  await expect.poll(async () => (await server("transcriber")).frames).toBeGreaterThan(frames + 3);
  // Every frame was whole, and one connection was enough for all of it.
  expect(await server("transcriber")).toMatchObject({ tickets: ["fixture-voice"], bad: 0 });
});

test("keeping one's voice out ends the stream, and coming back opens another", async ({
  page,
  server,
  rust,
}) => {
  const calls = await dictate(page, server, rust);
  await expect.poll(async () => (await server("transcriber")).loud).toBeGreaterThan(0);
  const out = button(page, "Keep my voice out");
  await expect(out).toHaveAttribute("aria-pressed", "false");
  await out.click();
  await expect(out).toHaveAttribute("aria-pressed", "true");
  await expect(bar(page)).toContainText("Being transcribed, without your voice");
  await expect.poll(async () => (await server("transcriber")).ends).toBe(1);
  const told = () => calls.sent("transcripts.opt_out");
  await expect.poll(told).toEqual([{ transcript: "t", out: true }]);
  await out.click();
  await expect(out).toHaveAttribute("aria-pressed", "false");
  await expect.poll(async () => (await server("transcriber")).tickets.length).toBe(2);
  expect((await told()).at(-1)).toEqual({ transcript: "t", out: false });
});

test("a transcriber without a model is named, and can be tried again", async ({
  page,
  server,
  rust,
}) => {
  await server("transcriber", { refuse: 4503 });
  await dictate(page, server, rust);
  const problem = page.getByRole("status").filter({ hasText: "the server has no speech model" });
  await expect(problem).toBeVisible();
  expect((await server("transcriber", { refuse: null })).frames).toBe(0);
  await problem.getByRole("button", { name: "Try again" }).click();
  await expect(problem).toHaveCount(0);
  await expect.poll(async () => (await server("transcriber")).loud).toBeGreaterThan(0);
});

test("one's voice can be kept out before anything for transcripts is loaded", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await rust("voice_is", "on its way");
  await calls.answer("transcripts.ticket", { token: "fixture-voice", expiresAt: 0 });
  await calls.answer("transcripts.opt_out", null);
  await join(page, calls, 0, { transcript: "t" });
  await expect(speech(page)).toBeVisible();
  const out = button(page, "Keep my voice out");
  await out.click();
  await expect(out).toHaveAttribute("aria-pressed", "true");
  await expect(bar(page)).toContainText("Being transcribed, without your voice");
  // The server hears of it as soon as it can be told, and nothing was sent in between.
  await rust("voice_is", "");
  await expect
    .poll(() => calls.sent("transcripts.opt_out"))
    .toEqual([{ transcript: "t", out: true }]);
  await expect(out).toHaveAttribute("aria-pressed", "true");
  expect(await server("transcriber")).toMatchObject({ tickets: [], frames: 0 });
});

test("whoever can't load what a transcript needs is told, and can try again", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await rust("voice_is", "missing");
  await join(page, calls, 0, { transcript: "t" });
  const problem = page.getByRole("status").filter({ hasText: "the transcriber can't be reached" });
  await expect(problem).toBeVisible();
  await rust("voice_is", "");
  await problem.getByRole("button", { name: "Try again" }).click();
  await expect(problem).toHaveCount(0);
  await expect(speech(page)).toBeVisible();
  // The transcript ends, and nothing about it is left.
  await calls.change(calls.call(seated()));
  await expect(speech(page)).toHaveCount(0);
  await expect(bar(page)).not.toContainText("Being transcribed");
});

test("whoever is alone is warned and can stay", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.change(
    calls.call([eli(7)], { aloneDeadline: Date.now() + 30_000, aloneTimeoutSeconds: 300 }),
  );
  await expect(page.getByText("You're alone here, so the call ends soon.")).toBeVisible();
  await button(page, "Stay").click();
  await expect.poll(() => calls.sent("calls.stay")).toEqual([{ call: "call", generation: 7 }]);
  await calls.change(calls.call(seated()));
  await expect(button(page, "Stay")).toHaveCount(0);
});

test("whoever a moderator muted can't unmute", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.change(calls.call([person("mira", 1), eli(7, { silenced: true })]));
  await expect(bar(page)).toContainText("A moderator has muted you");
  await expect(button(page, "Mute")).toHaveCount(0);
  await calls.change(calls.call(seated()));
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
});

test("a right to speak that comes back opens no microphone", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  const listens = eli(7, { rights: { ...everything, speak: false } });
  await calls.answer("calls.start", {
    type: "joined",
    call: calls.call([person("mira", 1), listens]),
    generation: 7,
    created: false,
  });
  await strip(page).getByRole("button", { name: "Join" }).click();
  await expect(bar(page)).toContainText("You can listen here");
  await calls.says(0, "connected");
  const microphones = async () =>
    (await calls.heard())[0].filter(([what]) => what === "microphone").length;
  // Somebody lets them speak. They never chose to be muted, and are.
  await calls.change(calls.call(seated()));
  const mute = button(page, "Mute");
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  await page.waitForTimeout(500);
  expect(await microphones()).toBe(0);
  await mute.click();
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await expect.poll(microphones).toBe(1);
});

test("a moderator takes a microphone away, gives it back, and puts somebody out", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  for (const name of ["calls.silence", "calls.remove"]) await calls.answer(name, null);
  await onStage(page, calls);
  const manage = button(page, "Manage Mira Solen");
  await expect(button(page, "Put in front").first()).toBeVisible();
  await expect(manage).toHaveCount(0);
  await rust("calls_moderated", true, true);
  await calls.change(calls.call(seated()));
  await expect(button(page, "Manage Eli Rowan")).toHaveCount(0);

  await manage.click();
  const about = page.getByRole("dialog", { name: "Mira Solen" });
  await button(about, "Take the microphone away").click();
  const silence = { call: "call", user: "mira" };
  await expect
    .poll(() => calls.sent("calls.silence"))
    .toEqual([{ ...silence, silenced: true }]);
  await calls.change(calls.call([person("mira", 1, { silenced: true }), eli(7)]));
  await expect(about).toContainText("Muted by a moderator");
  await button(about, "Give the microphone back").click();
  await expect
    .poll(async () => (await calls.sent("calls.silence")).at(-1))
    .toEqual({ ...silence, silenced: false });

  await button(about, "Remove from the call…").click();
  const sure = page.getByRole("dialog", { name: "Remove Mira Solen?" });
  await expect(sure).toContainText("until somebody lets them in again");
  expect(await calls.sent("calls.remove")).toEqual([]);
  await button(sure, "Remove").click();
  await expect
    .poll(() => calls.sent("calls.remove"))
    .toEqual([{ ...silence, removed: true }]);
  await calls.change(calls.call([eli(7)]));
  const out = page.getByText("You removed Mira Solen.");
  await expect(out).toBeVisible();
  await expect(manage).toHaveCount(0);
  await button(page, "Let them in again").click();
  await expect(out).toHaveCount(0);
  expect((await calls.sent("calls.remove")).at(-1)).toEqual({ ...silence, removed: false });
});

test("whoever is in a call can end it for everyone, after a question", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await calls.answer("calls.end", null);
  await onStage(page, calls);
  await button(page, "End for everyone…").click();
  const sure = page.getByRole("dialog", { name: "End this call for everyone?" });
  await expect(sure).toContainText("can leave instead");
  expect(await calls.sent("calls.end")).toEqual([]);
  await button(sure, "End the call").click();
  await expect.poll(() => calls.sent("calls.end")).toEqual([{ call: "call" }]);
});

test("the list of channels shows who is in a call, and who speaks in one's own", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await page.getByRole("link", { name: /^Notes/ }).click();
  await expect(heading(page)).toHaveText("Notes");
  const people = page.getByRole("list", { name: "People in its call" }).getByRole("listitem");
  await expect(people).toHaveText([/^Mira Solen\s*$/]);
  await page.goBack();
  await join(page, calls);
  await page.getByRole("link", { name: /^Notes/ }).click();
  await expect(people).toHaveText([/Mira Solen/, /Eli Rowan/]);
  await calls.says(0, "loud", "mira#1");
  await expect(people.first()).toContainText("Speaking");
  await calls.says(0, "silent", "mira#1");
  await expect(people.first()).not.toContainText("Speaking");
  const media = { muted: true, deafened: false, camera: false, sharing: true };
  await calls.change(calls.call([person("x", 2, { guest: "Ada", media }), eli(7)]));
  await expect(people).toHaveText([/Ada \(guest\).*Muted, Shares a screen/, /Eli Rowan/]);
  await calls.list();
  await expect(people).toHaveCount(0);
});

/** The devices of the computer, and what was chosen in this browser before. */
async function equipped(page, kept = {}) {
  await page.addInitScript((kept) => {
    const device = (kind, deviceId, label) => ({ kind, deviceId, label });
    const own = {
      enumerateDevices: async () => [
        device("audioinput", "desk", "Desk microphone"),
        device("videoinput", "top", "Top camera"),
      ],
      getUserMedia: async () => {
        throw new DOMException("The test says no.", "NotAllowedError");
      },
    };
    // Playwright's WebKit has none on some systems.
    if (navigator.mediaDevices) {
      // Not on the object itself: nobody holds that, so WebKit may make a new one.
      for (const [name, value] of Object.entries(own)) {
        Object.defineProperty(MediaDevices.prototype, name, { value });
      }
    } else {
      Object.defineProperty(navigator, "mediaDevices", { value: own });
    }
    const key = "aulora.devices";
    if (localStorage.getItem(key) === null) localStorage.setItem(key, JSON.stringify(kept));
  }, kept);
}
const chosen = (page) =>
  page.evaluate(() => JSON.parse(localStorage.getItem("aulora.devices")));

test("devices are chosen in the middle of a call, hold at once, and stay chosen", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { somethingNewer: "yes" });
  const calls = await arrive(page, server, rust);
  // Without these two, everything below would only say that there is nothing to choose.
  const listed = await page.evaluate(() => navigator.mediaDevices.enumerateDevices());
  expect(listed.map(({ label }) => label)).toEqual(["Desk microphone", "Top camera"]);
  await join(page, calls);
  const last = async (what) => (await calls.heard())[0].filter(([name]) => name === what).at(-1);
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  await dialog.getByRole("combobox", { name: "Microphone" }).selectOption("Desk microphone");
  await expect.poll(() => last("from")).toEqual(["from", "desk"]);
  await dialog.getByRole("slider", { name: "My level" }).fill("1.5");
  await expect.poll(() => last("filter")).toEqual(["filter", 1.5, false]);
  const opened = async () => (await calls.heard())[0].filter(([name]) => name === "microphone");
  const before = (await opened()).length;
  await dialog.getByRole("slider", { name: "My level" }).fill("0.5");
  await dialog.getByRole("slider", { name: "Gate" }).fill("0.25");
  await expect.poll(() => last("filter")).toEqual(["filter", 0.5, true]);
  // Moving them doesn't open the microphone each time.
  expect(await opened()).toHaveLength(before);
  await dialog.getByRole("slider", { name: "Level of the others" }).fill("0.5");
  await expect.poll(() => last("loudness")).toEqual(["loudness", 0.5]);
  await calls.says(0, "unshaped");
  await expect(dialog.getByText(/^This browser can't do all of that/)).toBeVisible();
  await dialog.getByRole("combobox", { name: "Largest picture of my camera" }).selectOption("1080p");
  await dialog.getByRole("checkbox", { name: "Join muted" }).check();
  expect(await chosen(page)).toEqual({
    somethingNewer: "yes",
    inputDeviceId: "desk",
    inputVolume: 0.5,
    noiseGateThreshold: 0.25,
    outputVolume: 0.5,
    videoResolution: "1080p",
    joinMuted: true,
  });
  // Whoever says no to the browser is told, and the test is over.
  await button(dialog, "Test the microphone").click();
  // The other place for alerts belongs to one's own picture, and is empty.
  await expect(dialog.getByRole("alert").filter({ hasText: /\S/ })).toHaveText(
    /doesn't let Aulora use the microphone/,
  );
  await expect(button(dialog, "Test the microphone")).toBeVisible();
  await page.keyboard.press("Escape");
  await button(page, "Camera").click();
  await expect.poll(() => calls.pictures()).toEqual([["camera", 1920, 1080]]);
});

test("what was chosen before holds for the next call", async ({ page, server, rust }) => {
  await equipped(page, { inputDeviceId: "desk", outputVolume: 0.5, joinMuted: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
  const heard = (await calls.heard())[0];
  expect(heard).toContainEqual(["loudness", 0.5]);
  expect(heard).toContainEqual(["mute", "microphone", true]);
  // Nobody's microphone is opened who comes in muted.
  expect(heard.map(([what]) => what)).not.toContain("microphone");
  await button(page, "Mute").click();
  await expect.poll(async () => (await calls.heard())[0]).toContainEqual(["from", "desk"]);
});

test("with push-to-talk one is heard only while something is held", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { pushToTalk: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const quiet = async () =>
    (await calls.heard())[0].filter(([what, which]) => what === "mute" && which === "microphone").at(-1)[2];
  const hold = button(page, "Hold to talk");
  // The button that was clicked is gone, and this is the one to go on with.
  await expect(hold).toBeFocused();
  expect(await quiet()).toBe(true);
  await page.keyboard.down("Space");
  await expect(hold).toHaveAttribute("aria-pressed", "true");
  expect(await quiet()).toBe(false);
  await page.keyboard.up("Space");
  await expect(hold).toHaveAttribute("aria-pressed", "false");
  expect(await quiet()).toBe(true);
  // From anywhere on the page, but a space in a text is a space.
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.down("Space");
  await expect.poll(quiet).toBe(false);
  await page.keyboard.up("Space");
  await expect.poll(quiet).toBe(true);
  await page.getByRole("link", { name: /^Notes/ }).click();
  await page.getByRole("link", { name: "Pad 1" }).click();
  const text = page.getByRole("textbox", { name: "Text" });
  await text.focus();
  await page.keyboard.down("Space");
  await expect(text).toHaveValue(" ");
  expect(await quiet()).toBe(true);
  await page.keyboard.up("Space");
  // Whoever is muted isn't heard by holding it.
  await button(page, "Mute").click();
  await expect(hold).toHaveCount(0);
  await text.fill("");
});

test("nothing is held for longer than it can be, and never into the next call", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { pushToTalk: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const quiet = async (line) =>
    (await calls.heard())[line]
      .filter(([what, which]) => what === "mute" && which === "microphone")
      .at(-1)[2];
  const hold = button(page, "Hold to talk");
  // A help program can only click, and then it goes on until the next one.
  const click = () => hold.evaluate((button) => button.click());
  await click();
  await expect(hold).toHaveAttribute("aria-pressed", "true");
  expect(await quiet(0)).toBe(false);
  // Whoever mutes in between holds nothing after it.
  await button(page, "Mute").click();
  await expect(hold).toHaveCount(0);
  await button(page, "Mute").click();
  await expect(hold).toHaveAttribute("aria-pressed", "false");
  expect(await quiet(0)).toBe(true);
  // Nor after the right to speak was gone.
  await click();
  await calls.change(calls.call([person("mira", 1), eli(7, { silenced: true })]));
  await expect(hold).toHaveCount(0);
  await calls.change(calls.call(seated()));
  await button(page, "Mute").click();
  await expect(hold).toHaveAttribute("aria-pressed", "false");
  // Nor in another call.
  await click();
  await expect(hold).toHaveAttribute("aria-pressed", "true");
  await button(page, "Leave").click();
  await calls.change(calls.call([person("mira", 1)]));
  await expect(strip(page)).toBeVisible();
  await join(page, calls, 1);
  await expect(hold).toHaveAttribute("aria-pressed", "false");
  expect(await quiet(1)).toBe(true);
});

test("whoever joins with their camera on can answer one call without it", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { joinWithCamera: true, backgroundOffered: true });
  const calls = await arrive(page, server, rust);
  await calls.change(
    calls.call([person("mira", 1)], {
      channel: "mira",
      status: "ringing",
      ringing: ["eli"],
      startedAt: Date.now(),
    }),
  );
  await calls.answer("calls.join", {
    type: "elsewhere",
    call: "call",
    channel: "mira",
  });
  const card = page.getByRole("region", { name: "Incoming call" });
  await card.getByRole("button", { name: "Answer without camera" }).click();
  // It still holds after a question.
  const question = page.getByRole("dialog");
  await expect(question).toBeVisible();
  await calls.answer("calls.join", {
    type: "joined",
    call: calls.call(seated(), { channel: "mira" }),
    generation: 7,
    created: false,
  });
  await question.getByRole("button", { name: "Move it here" }).click();
  await expect(bar(page)).toBeVisible();
  await calls.says(0, "connected");
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "false");
  expect(await calls.pictures()).toEqual([]);
  expect((await calls.sent("calls.join")).at(-1)).toMatchObject({ takeover: true });
});

for (const kind of ["voice", "video"]) {
  test(`nobody is seen in a ${kind} call before they turn their camera on`, async ({
    page,
    server,
    rust,
  }) => {
    await equipped(page);
    const calls = await arrive(page, server, rust);
    await join(page, calls, 0, { kind });
    const camera = button(page, "Camera");
    await expect(camera).toHaveAttribute("aria-pressed", "false");
    // Whatever else happens in the call.
    await calls.change(calls.call(seated(), { kind, room: 2 }));
    await expect.poll(async () => (await calls.heard()).length).toBe(2);
    await calls.says(1, "connected");
    await expect(button(page, "Mute")).toBeVisible();
    expect(await calls.pictures()).toEqual([]);
    expect(await calls.pictures(1)).toEqual([]);

    // The first time, one line says that the room can be covered.
    const offer = page.getByText("you can put something behind you");
    await expect(offer).toHaveCount(0);
    await camera.click();
    await isOn(camera);
    const can = await page.evaluate(() => !!document.querySelector("meta[name=cover-program]"));
    await expect(offer).toHaveCount(can ? 1 : 0);
    expect((await chosen(page)).backgroundOffered).toBe(can ? true : undefined);
  });

  test(`whoever wants it joins a ${kind} call with their camera on`, async ({
    page,
    server,
    rust,
  }) => {
    await equipped(page, {
      videoResolution: "360p",
      joinWithCamera: true,
      backgroundOffered: true,
    });
    const calls = await arrive(page, server, rust);
    await join(page, calls, 0, { kind });
    await expect.poll(() => calls.pictures()).toEqual([["camera", 640, 360]]);
    await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "true");
    // It was said before.
    await expect(page.getByText("you can put something behind you")).toHaveCount(0);
    // Another line in the same call is no new call: who turned it off keeps it off.
    await button(page, "Camera").click();
    await calls.change(calls.call(seated(), { kind, room: 2 }));
    await expect.poll(async () => (await calls.heard()).length).toBe(2);
    await calls.says(1, "connected");
    expect(await calls.pictures(1)).toEqual([]);
  });
}

test("one's own picture is seen before a call, and by nobody else", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page);
  await page.addInitScript(() => {
    if (!("MediaStream" in window && "MediaDevices" in window)) return;
    window.films = [];
    const value = async () => {
      const canvas = document.createElement("canvas");
      canvas.getContext("2d").fillRect(0, 0, 9, 9);
      const stream = canvas.captureStream();
      window.films.push(...stream.getTracks());
      return stream;
    };
    Object.defineProperty(MediaDevices.prototype, "getUserMedia", { value });
  });
  const calls = await arrive(page, server, rust);
  // Playwright's WebKit is built without pictures of a call.
  if (!(await page.evaluate(() => "films" in window))) return;
  const films = () =>
    page.evaluate(() => window.films.filter(({ readyState }) => readyState === "live").length);
  await button(strip(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  const own = dialog.getByRole("img", { name: "Your camera, which nobody else sees" });
  const show = button(dialog, "Show me my picture");
  await expect(show).toBeVisible();
  await expect(dialog.getByRole("checkbox", { name: "Join with my camera on" })).not.toBeChecked();
  expect(await films()).toBe(0);
  await show.click();
  await expect(own).toBeVisible();
  expect(await films()).toBe(1);
  await button(dialog, "Hide my picture").click();
  await expect(own).toHaveCount(0);
  expect(await films()).toBe(0);

  // The background is chosen beside it. Without it there is no picture, not even here.
  await show.click();
  await expect(own).toBeVisible();
  await dialog.getByRole("combobox", { name: "Background" }).selectOption("Dusk");
  await expect(dialog.getByText(/^Your background can’t be covered right now/)).toBeVisible();
  await expect(own).toHaveCount(0);
  expect(await films()).toBe(0);
  expect((await behind(rust)).at(-1)).toEqual(["colors", ["#1e1b4b", "#7c3aed", "#f472b6"]]);
  await dialog.getByRole("combobox", { name: "Background" }).selectOption("My room, as it is");

  // It ends with the dialog, and nothing of it goes into the call.
  await show.click();
  await expect(own).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect.poll(films).toBe(0);
  await join(page, calls);
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "false");
  expect(await calls.pictures()).toEqual([]);
});

test("a screen is shared in the size and at the rate that was chosen", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page);
  const calls = await arrive(page, server, rust);
  const can = await page.evaluate(() => Boolean(navigator.mediaDevices?.getDisplayMedia));
  await join(page, calls);
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  const size = dialog.getByRole("combobox", { name: "Largest picture of a shared screen" });
  await expect(dialog.getByRole("combobox", { name: "Camera", exact: true })).toBeVisible();
  await expect(size).toHaveCount(can ? 1 : 0);
  if (!can) return;
  await size.selectOption("4K");
  await dialog.getByRole("combobox", { name: "Pictures of it in a second" }).selectOption("60");
  await expect(dialog.getByText(/^60 is for films and games/)).toBeVisible();
  await dialog.getByRole("checkbox", { name: /^Share the sound too/ }).uncheck();
  await page.keyboard.press("Escape");
  await button(page, "Share screen").click();
  await expect.poll(() => calls.pictures()).toEqual([["share", 60]]);
  const like = (await calls.heard())[0].filter(([what]) => what === "share like");
  expect(like).toEqual([["share like", 2160, false]]);
});

test("on a poor connection the camera gets smaller and goes off, and that can be undone", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  await camera.click();
  await isOn(camera);
  const lowered = async () => (await calls.heard())[0].filter(([what]) => what === "lower");
  // Somebody else's connection is no reason.
  await calls.says(0, "poor", "mira#1");
  await calls.says(0, "poor", "eli#7");
  await expect(page.getByText(/so your camera sends a smaller picture/)).toBeVisible();
  expect(await lowered()).toEqual([["lower", true]]);
  await isOn(camera);
  await expect(page.getByText(/so your camera was turned off/)).toBeVisible();
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  expect((await calls.pictures()).at(-1)).toEqual(["stop", "camera"]);
  await button(page, "Undo").click();
  await isOn(camera);
  await expect(button(page, "Undo")).toHaveCount(0);
  expect((await lowered()).at(-1)).toEqual(["lower", false]);
});

test("a workspace can turn off that a camera gets smaller, also during a call", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  await camera.click();
  await calls.says(0, "poor", "eli#7");
  const smaller = page.getByText(/so your camera sends a smaller picture/);
  await expect(smaller).toBeVisible();
  await rust("calls_allowed", true, false);
  await expect(smaller).toHaveCount(0);
  const lowered = (await calls.heard())[0].filter(([what]) => what === "lower");
  expect(lowered).toEqual([["lower", true], ["lower", false]]);
  // The connection is still poor, and longer than it takes to turn a camera off.
  await page.waitForTimeout(11_000);
  await isOn(camera);
  await expect(smaller).toHaveCount(0);
});

test("what is said stands beside the stage, and can be read afterwards", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await onStage(page, calls);
  const text = button(page, "Text of the call");
  await expect(text).toHaveCount(0);
  await calls.change(calls.call(seated(), { transcript: "t" }));
  await expect(text).toHaveAttribute("aria-pressed", "false");
  await text.click();
  await expect(page.getByText("What is said in t")).toBeVisible();
  await expect(page.getByRole("region", { name: "Stage" })).toBeVisible();
  await calls.change(calls.call(seated()));
  await expect(page.getByText("What is said in t")).toHaveCount(0);
  const read = bar(page).getByRole("link", { name: "Open the transcript" });
  await expect(read).toHaveAttribute("href", "/transcripts/t");
  // The next one begins, and takes the place of the last.
  await calls.change(calls.call(seated(), { transcript: "u" }));
  await expect(read).toHaveAttribute("href", "/transcripts/u");
  await expect(page.getByText("What is said in u")).toBeVisible();
});

/** A small window that a test can see: a real one isn't a page for Playwright. */
const floating = (page) =>
  page.addInitScript(() => {
    const requestWindow = async ({ width, height }) => {
      const small = window.open("about:blank", "small", `popup,width=${width},height=${height}`);
      // Firefox replaces the empty page of a new window once, a moment later.
      await new Promise((done) => setTimeout(done, 500));
      return small;
    };
    Object.defineProperty(window, "documentPictureInPicture", { value: { requestWindow } });
  });

/** Clicks a button that closes the window it is in, which can be gone before the click ends. */
async function closes(small, name) {
  const closed = small.waitForEvent("close");
  await button(small, name)
    .click()
    .catch((error) => {
      if (!small.isClosed()) throw error;
    });
  await closed;
}

test("a small window shows whoever spoke last, and can mute and leave", async ({
  page,
  server,
  rust,
}) => {
  // Only Chrome and Edge have it. An ordinary window behaves the same for the page.
  await floating(page);
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await calls.change(calls.call([...seated(), person("theo", 9)]));
  const open = button(page, "Small window");
  await expect(open).toHaveAttribute("aria-pressed", "false");
  const opened = page.waitForEvent("popup");
  await open.click();
  const small = await opened;
  await expect(open).toHaveAttribute("aria-pressed", "true");
  await expect(small.getByText("Mira Solen")).toBeVisible();
  // It has the page's style, so the letter is large.
  const letter = small.locator(".letter");
  await expect(letter).toHaveText("M");
  await expect(letter).toHaveCSS("font-size", "32px");
  await expect.poll(async () => (await calls.size("mira#1"))?.[0] ?? 0).toBeGreaterThan(0);
  await calls.says(0, "loud", "theo#9");
  await expect(small.getByText("Theo Park")).toBeVisible();
  await calls.says(0, "silent", "theo#9");
  await expect.poll(() => calls.size("mira#1")).toBeNull();
  await expect(small.getByText("Theo Park")).toBeVisible();

  await button(small, "Mute").click();
  await expect(button(small, "Mute")).toHaveAttribute("aria-pressed", "true");
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
  await closes(small, "Back to Aulora");
  await expect(open).toHaveAttribute("aria-pressed", "false");
  await expect.poll(() => calls.size("theo#9")).toBeNull();

  // Leaving there ends the call, and the window goes with it.
  const again = page.waitForEvent("popup");
  await open.click();
  await closes(await again, "Leave");
  await expect(bar(page)).toHaveCount(0);
});

test("a workspace can turn the small window off, also while it is open", async ({
  page,
  server,
  rust,
}) => {
  await floating(page);
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const open = button(page, "Small window");
  // Once while the browser still opens it, and once while somebody looks at it.
  for (const waits of [false, true]) {
    const opened = page.waitForEvent("popup");
    await open.click();
    const small = await opened;
    if (waits) await expect(button(small, "Mute")).toBeVisible();
    const gone = small.waitForEvent("close");
    await rust("calls_allowed", false, true);
    await gone;
    await expect(open).toHaveCount(0);
    await expect(bar(page)).toBeVisible();
    await rust("calls_allowed", true, true);
    await expect(open).toHaveAttribute("aria-pressed", "false");
  }
});

test("a browser without small windows offers none", async ({ page, server, rust }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, "documentPictureInPicture", { value: undefined });
    Object.defineProperty(Document.prototype, "pictureInPictureEnabled", { value: false });
  });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await expect(button(page, "Devices").first()).toBeVisible();
  await expect(button(page, "Small window")).toHaveCount(0);
});

/** What was put behind this person so far. */
const behind = (rust) => rust("covered_with");

test("a room that is hidden is covered from the first picture", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { backgroundEffect: "blur", joinWithCamera: true });
  const calls = await arrive(page, server, rust);
  await rust("cover_is", "on its way");
  // They want their camera on when they join, and it goes on once the room can be covered.
  await join(page, calls, 0, { kind: "video" });
  const camera = button(page, "Camera");
  await expect(button(page, "Mute")).toBeVisible();
  await expect(camera).toHaveAttribute("aria-busy", "true");
  // Nobody is told that it is on, and nothing of the room is sent.
  expect((await calls.sent("calls.set_media")).filter((media) => media.camera)).toEqual([]);
  expect(await calls.pictures()).toEqual([]);
  await rust("cover_is", "");
  await isOn(camera);
  expect(await calls.pictures()).toEqual([["covered", 1280, 720]]);
  expect(await behind(rust)).toEqual([["blur", true]]);

  // It is off at once if the computer can't keep up, and its owner reads why.
  await rust("cover_is_slow");
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  expect((await calls.pictures()).at(-1)).toEqual(["stop", "camera"]);
  const question = page.getByRole("dialog", { name: "Your camera is off" });
  await expect(question).toContainText("This computer isn’t fast enough to cover your background.");
  await button(question, "Leave it off").click();
  await expect(question).toHaveCount(0);
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  const before = await calls.pictures();
  expect(before.some(([what]) => what === "camera")).toBe(false);

  // Only whoever says so shows their room, and it is their choice from then on.
  await camera.click();
  await isOn(camera);
  await rust("cover_is_slow");
  await button(question, "Turn it on and show my room").click();
  await isOn(camera);
  expect((await calls.pictures()).at(-1)).toEqual(["camera", 1280, 720]);
  expect(await chosen(page)).toMatchObject({ backgroundEffect: "none" });
});

test("a camera that can't take the place of another one turns both off", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { backgroundOffered: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  await camera.click();
  await isOn(camera);
  await rust("engine_picture", "NotReadableError");
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  await dialog.getByRole("combobox", { name: "Camera", exact: true }).selectOption("Top camera");
  const opened = ["camera", 1280, 720];
  // The first goes before the second is opened, and the line hears that nothing is left.
  await expect
    .poll(() => calls.pictures())
    .toEqual([opened, ["stop", "camera"], opened, ["stop", "camera"]]);
  await page.keyboard.press("Escape");
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByRole("alert").filter({ hasText: "Nobody sees you" })).toBeVisible();
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ camera: false });
});

test("a larger picture that fails doesn't leave the smaller one on", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { backgroundOffered: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await button(page, "Camera").click();
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "true");
  await rust("engine_picture", "NotReadableError");
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  await dialog.getByRole("combobox", { name: "Largest picture of my camera" }).selectOption("1080p");
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["stop", "camera"]);
  await page.keyboard.press("Escape");
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "false");
});

test("a background that is chosen while the camera opens covers the first picture", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page);
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await rust("engine_asks", true);
  const camera = button(page, "Camera");
  await camera.click();
  await expect(camera).toHaveAttribute("aria-busy", "true");
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  await dialog.getByRole("combobox", { name: "Background" }).selectOption("Dusk");
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["covered", 1280, 720]);
  await rust("engine_asks", false);
  await expect(camera).toHaveAttribute("aria-busy", "false");
  await isOn(camera);
  const sent = (await calls.heard())[0].filter(([what]) => what === "sends");
  expect(sent).toEqual([["sends", "covered"]]);
});

test("a camera that is still opening can be taken back, and its answer counts for nothing", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { backgroundOffered: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  const sent = async () => (await calls.heard())[0].filter(([what]) => what === "sends");
  await rust("engine_asks", true);
  await camera.click();
  await expect(camera).toHaveAttribute("aria-pressed", "true");
  await camera.click();
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await rust("engine_asks", false);
  // Twice as long as the engine waits between two looks.
  await page.waitForTimeout(100);
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  expect(await sent()).toEqual([]);

  // An old one that fails late says nothing about the new one, which works.
  await rust("engine_asks", true);
  await rust("engine_picture", "NotReadableError");
  await camera.click();
  await camera.click();
  await rust("engine_picture", "");
  await camera.click();
  await rust("engine_asks", false);
  await expect(camera).toHaveAttribute("aria-busy", "false");
  await isOn(camera);
  expect(await sent()).toEqual([["sends", "camera"]]);
  expect((await calls.pictures()).at(-1)).toEqual(["camera", 1280, 720]);
  await expect(page.getByRole("alert").filter({ hasText: "Nobody sees you" })).toHaveCount(0);
});

test("whatever the line says last about a camera or a microphone is what one reads", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { backgroundOffered: true });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  const [unseen, unheard, deaf] = ["Nobody sees you", "Nobody hears you", "doesn't play any sound"].map(
    (hasText) => page.getByRole("alert").filter({ hasText }),
  );
  await camera.click();
  await isOn(camera);
  // The old one goes just as the new one comes.
  await calls.says(0, "camera unplugged");
  await expect(unseen).toBeVisible();
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  await calls.says(0, "camera on");
  await expect(unseen).toHaveCount(0);
  await isOn(camera);
  await expect
    .poll(async () => (await calls.sent("calls.set_media")).at(-1))
    .toMatchObject({ camera: true });
  // Whoever has turned it off isn't seen again by a late word.
  await camera.click();
  await calls.says(0, "camera on");
  await expect(camera).toHaveAttribute("aria-pressed", "false");

  await calls.says(0, "unplugged");
  await expect(unheard).toBeVisible();
  // That somebody hears nothing takes nothing away from that nobody hears them.
  await calls.says(0, "blocked");
  await expect(deaf).toBeVisible();
  await calls.says(0, "plays");
  await expect(deaf).toHaveCount(0);
  await expect(unheard).toBeVisible();
  await calls.says(0, "microphone on");
  await expect(unheard).toHaveCount(0);
  await calls.says(0, "microphone refused");
  await expect(unheard).toBeVisible();
  await button(page, "Try again").click();
  await expect(unheard).toHaveCount(0);
  // LiveKit itself has muted them.
  await calls.says(0, "microphone muted");
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
});

test("another microphone that can't be opened doesn't leave the old one on", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page);
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const last = async () =>
    (await calls.heard())[0].filter(([, what]) => what === "microphone").at(-1);
  await rust("engine_microphone", "NotReadableError");
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  const microphone = dialog.getByRole("combobox", { name: "Microphone" });
  await microphone.selectOption("Desk microphone");
  await expect.poll(last).toEqual(["stop", "microphone"]);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("alert").filter({ hasText: "Nobody hears you" })).toBeVisible();

  // Whoever is muted and takes another one isn't heard through the old one at first.
  await rust("engine_microphone", "");
  await button(page, "Try again").click();
  await button(page, "Mute").click();
  await button(bar(page), "Devices").click();
  await microphone.selectOption("The system's choice");
  await expect.poll(last).toEqual(["stop", "microphone"]);
});

test("whoever was muted and loads the page again comes back muted", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await button(page, "Mute").click();
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
  await page.reload();
  await expect(strip(page)).toBeVisible();
  // Nobody comes back into a call by themselves.
  await expect(bar(page)).toHaveCount(0);
  calls.told = [];
  await join(page, calls);
  await expect(button(page, "Mute")).toHaveAttribute("aria-pressed", "true");
  const heard = (await calls.heard())[0].map(([what]) => what);
  expect(heard).not.toContain("microphone");
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "false");
});

test("a cover that can't be loaded leaves the camera off", async ({ page, server, rust }) => {
  await equipped(page, { backgroundEffect: "image", backgroundImage: "sand" });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await rust("cover_is", "missing");
  const camera = button(page, "Camera");
  await camera.click();
  const question = page.getByRole("dialog", { name: "Your camera is off" });
  await expect(question).toContainText("Your background can’t be covered right now.");
  await page.keyboard.press("Escape");
  await expect(question).toHaveCount(0);
  await expect(camera).toHaveAttribute("aria-pressed", "false");
  expect((await calls.pictures()).filter(([what]) => what !== "stop")).toEqual([]);
  // The next click asks for it again.
  await rust("cover_is", "");
  await camera.click();
  await isOn(camera);
  expect(await behind(rust)).toEqual([["colors", ["#fef3c7", "#fdba74", "#fb7185"]]]);
});

test("a background is chosen in a call, and also a picture of one's own", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const camera = button(page, "Camera");
  await camera.click();
  await isOn(camera);
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  const background = dialog.getByRole("combobox", { name: "Background" });
  await expect(background).toHaveValue("room");
  await rust("cover_is", "on its way");
  await background.selectOption("Dusk");
  // The room is gone at once, and not only when the other is here.
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["stop", "camera"]);
  await rust("cover_is", "");
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["covered", 1280, 720]);
  expect(await chosen(page)).toMatchObject({ backgroundEffect: "image", backgroundImage: "dusk" });

  // One pixel in red.
  const picture = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==",
    "base64",
  );
  const field = dialog.getByLabel("Use a picture of mine");
  await field.setInputFiles({ name: "mine.png", mimeType: "image/png", buffer: picture });
  await expect(background).toHaveValue("custom");
  await expect.poll(async () => (await behind(rust)).at(-1)?.[0]).toBe("picture");
  const kept = () => page.evaluate(() => localStorage.getItem("aulora.background"));
  expect(await kept()).toMatch(/^data:image\/jpeg;base64,/);
  await field.setInputFiles({ name: "no.png", mimeType: "image/png", buffer: Buffer.from("no") });
  await expect(dialog.getByText("This browser can't read that picture.")).toBeVisible();
  await expect(background).toHaveValue("custom");

  // Without the picture the room is still covered.
  await button(dialog, "Forget my picture").click();
  await expect(background).toHaveValue("strong");
  await expect.poll(async () => (await behind(rust)).at(-1)).toEqual(["blur", true]);
  expect(await kept()).toBeNull();
  await background.selectOption("My room, as it is");
  await expect.poll(async () => (await calls.pictures()).at(-1)).toEqual(["camera", 1280, 720]);
});

test("the network takes hiss away and leaves a voice, in this browser", async ({ page }) => {
  await start(page, "/chat/porch");
  // The files of the build, on the thread for sound, but with a sound that is made up.
  const change = (what, broken = false) =>
    page.evaluate(async ({ what, broken }) => {
      const named = (name) => document.querySelector(`meta[name=${name}]`).content;
      const network = broken
        ? new ArrayBuffer(8)
        : await (await fetch(named("quiet"))).arrayBuffer();
      const RATE = 48_000;
      const context = new OfflineAudioContext(1, 3 * RATE, RATE);
      await context.audioWorklet.addModule(named("voice"));
      const buffer = context.createBuffer(1, 3 * RATE, RATE);
      const sound = buffer.getChannelData(0);
      let [seed, once, twice] = [1, 0, 0];
      for (let at = 0; at < sound.length; at++) {
        if (what === "hiss") {
          seed = (Math.imul(seed, 1_664_525) + 1_013_904_223) >>> 0;
          once += 0.5 * ((seed >>> 16) / 65_536 - 0.5 - once);
          twice += 0.5 * (once - twice);
          sound[at] = twice;
        } else {
          for (let tone = 1; tone < 25; tone++) {
            sound[at] += Math.sin((2 * Math.PI * 140 * tone * at) / RATE) / tone;
          }
        }
      }
      // After a second, when also the delay is over.
      const loud = (all) => {
        const part = all.subarray(RATE);
        return 10 * Math.log10(part.reduce((sum, one) => sum + one * one, 0) / part.length + 1e-12);
      };
      const wanted = what === "hiss" ? -50 : -26;
      const gain = 10 ** ((wanted - loud(sound)) / 20);
      for (let at = 0; at < sound.length; at++) sound[at] *= gain;
      const source = new AudioBufferSourceNode(context, { buffer });
      const processorOptions = { gain: 1, open: 0, network };
      const filter = new AudioWorkletNode(context, "filter", {
        processorOptions,
        outputChannelCount: [1],
      });
      const said = new Promise((done) => {
        filter.port.onmessage = ({ data }) => done(data);
        filter.onprocessorerror = () => done("it failed");
        setTimeout(done, 5_000, "nothing");
      });
      source.connect(filter).connect(context.destination);
      source.start();
      const out = (await context.startRendering()).getChannelData(0);
      // A filter that has failed gives nothing at all, which is also without hiss.
      const silent = out.every((one) => one === 0);
      return { by: loud(out) - wanted, silent, said: await said };
    }, { what, broken });
  const voice = await change("voice");
  expect(voice).toMatchObject({ silent: false, said: { network: true } });
  expect(Math.abs(voice.by)).toBeLessThan(1);
  const hiss = await change("hiss");
  expect(hiss).toMatchObject({ silent: false, said: { network: true } });
  expect(hiss.by).toBeLessThan(-20);
  // Without the network the voice still goes through, and the page hears of it.
  const without = await change("voice", true);
  expect(without).toMatchObject({ silent: false, said: { network: false } });
  expect(Math.abs(without.by)).toBeLessThan(1);
});

test("the network is offered with its licence, and takes the browser's place", async ({
  page,
  server,
  rust,
}) => {
  await equipped(page, { noise: "network" });
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  const about = async (what) => (await calls.heard())[0].filter(([name]) => name === what);
  await expect.poll(() => about("network")).not.toHaveLength(0);
  await button(bar(page), "Devices").click();
  const dialog = page.getByRole("dialog", { name: "Sound and camera" });
  const noise = dialog.getByRole("combobox", { name: "Noise" });
  await expect(noise).toHaveValue("network");
  const licence = await dialog.getByRole("link", { name: "Licence of RNNoise" }).getAttribute("href");
  const text = await page.request.get(licence);
  expect(text.ok()).toBe(true);
  expect(await text.text()).toContain("Xiph.Org Foundation");
  const opened = (await about("microphone")).length;
  await noise.selectOption("Remove steady noise");
  await expect.poll(async () => (await about("microphone")).length).toBe(opened + 1);
  await expect(dialog.getByRole("link", { name: "Licence of RNNoise" })).toHaveCount(0);
  expect(await chosen(page)).toMatchObject({ noise: "usual" });
});

test("a new version waits for the end of the call", async ({ page, server, rust, browserName }) => {
  test.skip(
    browserName !== "chromium",
    "It needs a worker and a Secure cookie on plain localhost together.",
  );
  const site = "http://localhost:38300/";
  await start(page, site);
  await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true);
  const calls = await arrive(page, server, rust, site);
  await join(page, calls);
  let loads = 0;
  page.on("load", () => (loads += 1));
  await server("release");
  await page.evaluate(async () => (await navigator.serviceWorker.ready).update());
  await expect(page.getByText(/A new version is ready/)).toBeVisible();
  // There is no button that would end the call.
  await expect(button(page, "Reload")).toHaveCount(0);
  await button(page, "Reload after the call").click();
  await expect(page.getByText("Aulora reloads once your call has ended.")).toBeVisible();
  // Another line in the same call isn't its end.
  await calls.says(0, "resuming");
  await calls.says(0, "connected");
  await page.waitForTimeout(1_500);
  expect(loads).toBe(0);
  await expect(bar(page)).toContainText("Porch");
  const loaded = page.waitForEvent("load");
  await button(bar(page), "Leave").click();
  await loaded;
  await expect(strip(page)).toBeVisible();
  await expect(page.getByText(/A new version is ready|Aulora reloads/)).toHaveCount(0);
});

test("a new version that nobody asked for waits after the call too", async ({
  page,
  server,
  rust,
  browserName,
}) => {
  test.skip(browserName !== "chromium", "As above.");
  const site = "http://localhost:38300/";
  await start(page, site);
  await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true);
  const calls = await arrive(page, server, rust, site);
  await join(page, calls);
  await server("release");
  await page.evaluate(async () => (await navigator.serviceWorker.ready).update());
  await expect(button(page, "Reload after the call")).toBeVisible();
  let loads = 0;
  page.on("load", () => (loads += 1));
  await button(bar(page), "Leave").click();
  await expect(bar(page)).toHaveCount(0);
  // Only a click brings it, as without a call.
  await expect(button(page, "Reload")).toBeVisible();
  expect(loads).toBe(0);
});

test("on a wide page the rail has the call, and on a narrow one the bar has all of it", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  const box = page.getByRole("region", { name: "Call controls" });
  await expect(box).toHaveCount(0);
  await join(page, calls);
  // Each is there once, wherever it stands.
  for (const name of ["Mute", "Deafen", "Leave"]) await expect(button(page, name)).toHaveCount(1);
  if (phone()) {
    await expect(box).toHaveCount(0);
    await expect(button(bar(page), "Mute")).toBeVisible();
    return;
  }
  await expect(button(bar(page), "Mute")).toHaveCount(0);
  await expect(box).toContainText(/1:\d\d/);
  await button(box, "Mute").click();
  await expect(button(box, "Mute")).toHaveAttribute("aria-pressed", "true");
  await box.getByRole("link", { name: "Open the call" }).click();
  await expect(heading(page)).toHaveText("Porch");
  await button(box, "Hang up").click();
  await expect(box).toHaveCount(0);
  await expect(bar(page)).toHaveCount(0);
  await expect.poll(() => calls.sent("calls.leave")).toHaveLength(1);
});

test("signing out ends the call", async ({ page, server, rust }) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await server("sign-out");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
  await expect.poll(async () => (await calls.heard())[0].at(-1)).toEqual(["leave"]);
});

const none = { available: false, calls: [] };
const notSetUp = "Calls aren't set up on this server.";

test("a server without calls says so, and they can come at any time", async ({
  page,
  server,
  rust,
}) => {
  const calls = new Calls(server, rust);
  await server("play", { stream: "calls", snapshot: none, kind: "calls", data: none });
  await start(page, "/chat/porch");
  // Many servers have none on purpose, so the button stays and is quiet.
  const quiet = strip(page).getByRole("button", { name: "Join" });
  await expect(quiet).toHaveAttribute("aria-disabled", "true");
  await expect(quiet).toHaveAccessibleDescription(notSetUp);
  const said = strip(page).getByRole("status");
  await expect(said).toHaveText("");
  const more = strip(page).getByRole("link", { name: "Open the administration" });
  await expect(more).toHaveCount(0);
  await quiet.focus();
  await page.keyboard.press("Enter");
  await expect(said).toHaveText(notSetUp);
  await expect(quiet).toBeFocused();
  expect(await calls.sent("calls.start")).toEqual([]);
  // Whoever owns the server finds the reason there.
  await expect(more).toHaveAttribute("href", "/admin");
  // LiveKit has a right address now, and the server tells everyone.
  await calls.list(calls.call([person("mira", 1)]));
  await expect(strip(page)).toContainText("Mira Solen is in the call.");
  await expect(quiet).toHaveAttribute("aria-disabled", "false");
  await expect(quiet).toHaveAccessibleDescription("");
  await expect(quiet).toBeFocused();
  await expect(more).toHaveCount(0);
  // Switched off by somebody, which is no riddle for its owner.
  await rust("calls_switched", false);
  await server("play", { stream: "calls", snapshot: none, kind: "calls", data: none });
  await quiet.click({ force: true });
  await expect(said).toHaveText("Calls are switched off in this workspace.");
  await expect(more).toHaveCount(0);
});

test("a link to a call on a server without calls says so at once", async ({ page, server }) => {
  await server("play", { stream: "calls", snapshot: none, kind: "calls", data: none });
  await start(page, "/calls/call");
  await expect(page.locator("[data-view]:not([inert])").getByText(notSetUp)).toBeVisible();
});

test("calls that come with a restart of the server are noticed", async ({ page, server, rust }) => {
  const calls = new Calls(server, rust);
  await server("play", { stream: "calls", snapshot: none, kind: "calls", data: none });
  await start(page, "/chat/porch");
  const button = strip(page).getByRole("button", { name: "Join" });
  await expect(button).toHaveAttribute("aria-disabled", "true");
  // An operator has set them up. No event says so, only the server's new list.
  const all = { available: true, calls: [calls.call([person("mira", 1)])] };
  await server("play", { stream: "calls", snapshot: all });
  await server("drop");
  await expect(button).toHaveAttribute("aria-disabled", "false", { timeout: 30_000 });
});

test("a call that the server stops says why, there and on its page", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  await join(page, calls);
  await bar(page).getByRole("link", { name: "Porch" }).click();
  await expect(heading(page)).toHaveText("Porch");
  await server("play", { stream: "calls", snapshot: none, kind: "calls", data: none });
  const text = "The call was stopped, because calls don't work on this server any more.";
  const view = page.locator("[data-view]:not([inert])");
  await expect(view.getByText(text)).toBeVisible();
  await expect(view.getByRole("button", { name: "Join" })).toHaveCount(0);
  await expect(page.getByRole("status").filter({ hasText: text })).toBeVisible();
  await expect(bar(page)).toHaveCount(0);
  expect((await calls.heard())[0].at(-1)).toEqual(["leave"]);
  // Back again, so nothing says any more that there are none.
  await calls.list();
  await expect(view.getByText("The server stopped the call.")).toBeVisible();
});

test("without calls there is nothing about them", async ({ page }) => {
  await start(page, "/chat/porch");
  await expect(heading(page)).toBeVisible();
  await expect(strip(page)).toHaveCount(0);
});

test("the call of a meeting without a channel has the meeting's title", async ({
  page,
  server,
  rust,
}) => {
  const calls = new Calls(server, rust);
  const more = { id: "planned", channel: null };
  await calls.list(calls.call([person("mira", 1)], more));
  await start(page, "/calls/planned");
  await expect(heading(page)).toHaveText("Trail review");
});

test("a transcript is started and ended in the bar, or it says why not", async ({
  page,
  server,
  rust,
}) => {
  const calls = await arrive(page, server, rust);
  const service = {
    installed: true,
    ready: false,
    model: "fixture",
    modelStatus: "notInstalled",
    progress: null,
    error: null,
  };
  await calls.answer("transcripts.service", service);
  await calls.answer("transcripts.start", "t");
  await calls.answer("transcripts.stop", null);
  await join(page, calls);
  const transcribe = button(page, "Transcribe");
  await expect(transcribe).toHaveAttribute("aria-pressed", "false");
  await transcribe.click();
  await expect(page.getByText("The transcriber has no speech model yet.")).toBeVisible();
  expect(await calls.sent("transcripts.start")).toEqual([]);
  await button(page, "Dismiss").click();
  await calls.answer("transcripts.service", { ...service, ready: true, modelStatus: "ready" });
  await transcribe.click();
  await expect.poll(() => calls.sent("transcripts.start")).toEqual([{ call: "call" }]);
  await calls.change(calls.call(seated(), { transcript: "t" }));
  await expect(transcribe).toHaveAttribute("aria-pressed", "true");
  await transcribe.click();
  await expect.poll(() => calls.sent("transcripts.stop")).toEqual([{ transcript: "t" }]);
});
