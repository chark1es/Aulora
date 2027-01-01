// A guest's visit, with a server that the test plays: the link, the form, the
// lobby, the call and each way it can end. Sound and pictures are tried in
// tests/call.
import { nameless, shape, tooWide, walk } from "./pages.mjs";
import { expect, phone, test } from "./support.mjs";

const code = `agu_${"0123456789abcdef".repeat(4)}`;
const heading = (page) => page.getByRole("heading", { level: 1 });
const field = (page, name) => page.getByRole("textbox", { name });
const button = (page, name) => page.getByRole("button", { name, exact: true });

const gone = { code: "not_found", message: "This guest link isn't available." };
const rights = { speak: true, camera: true, share: false };
const person = (identity, name, more = {}) => ({
  identity,
  name,
  guest: false,
  own: false,
  joinedAt: 0,
  media: { muted: false, deafened: false, camera: false, sharing: false },
  silenced: false,
  ...more,
});
const ada = person("g-1", "Ada", { guest: true, own: true });

/** The visit as the server has it. */
class Visit {
  constructor(server) {
    this.server = server;
    this.version = 0;
  }

  answer(name, output, failure) {
    return this.server("answer", { name: `guest.${name}`, output, failure });
  }

  opens(more = {}) {
    const preview = { title: "Roof repairs", open: true, startsAt: null, opensAt: null, ...more };
    return this.answer("preview", preview);
  }

  is(status, more = {}) {
    this.version += 1;
    return this.answer("watch", {
      version: `v${this.version}`,
      status,
      name: "Ada",
      affiliation: null,
      expiresAt: Date.now() + 600_000,
      room: null,
      ...more,
    });
  }

  admits(people, more = {}) {
    const room = {
      title: "Roof repairs",
      status: "active",
      room: 1,
      startedAt: Date.now() - 65_000,
      people,
      rights,
      transcript: null,
      optedOut: false,
      report: false,
      ...more,
    };
    return this.is("admitted", { room });
  }

  /** What was sent to one of the routes. */
  async sent(name) {
    this.log = [...(this.log ?? []), ...(await this.server("log")).log];
    return this.log.filter((one) => one.guest === name);
  }
}

test.beforeEach(async ({ server }) => {
  for (const [name, output] of [
    ["knock", null],
    ["leave", null],
    ["media", "held"],
    ["opt-out", null],
    ["relay", null],
  ]) {
    await server("answer", { name: `guest.${name}`, output });
  }
});

async function open(page) {
  await page.goto(`/call/guest#${code}`);
  await expect(heading(page)).toHaveText("Roof repairs");
}

async function ask(page, visit) {
  await visit.opens();
  await visit.is("pending");
  await open(page);
  await field(page, "Your name").fill("  Ada ");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
}

test("the page is a program of its own and keeps the code to itself", async ({ page, server }) => {
  const visit = new Visit(server);
  await server("sign-in");
  await visit.opens();
  const requests = [];
  page.on("request", (request) => requests.push(request));
  await open(page);
  expect(page.url()).not.toContain("agu_");
  // In another tab, or it would take the form away.
  const licences = page.getByRole("link", { name: "Licences" });
  await expect(licences).toHaveAttribute("href", "/licences.html");
  await expect(licences).toHaveAttribute("target", "_blank");
  expect(requests.some((request) => request.url().includes("agu_"))).toBe(false);
  // Nothing of the client was loaded, and nothing is kept for others to find. Only this tab has
  // the code, until somebody has asked to be let in with it.
  expect(requests.some((request) => /assets\/(app|part)/.test(request.url()))).toBe(false);
  const left = await page.evaluate(async () => ({
    databases: (await indexedDB.databases()).length,
    keys: localStorage.length,
    tab: Object.keys(sessionStorage),
    workers: (await navigator.serviceWorker?.getRegistrations())?.length ?? 0,
  }));
  expect(left).toEqual({ databases: 0, keys: 0, tab: ["aulora.guest.code"], workers: 0 });
  // A member's cookie exists here and still isn't sent.
  expect((await visit.sent("preview")).map(({ cookie }) => cookie)).toEqual([false]);
});

test("a link that can't be used says so", async ({ page, server }) => {
  for (const address of ["/call/guest", "/call/guest#agu_short"]) {
    await page.goto("about:blank");
    await page.goto(address);
    await page.reload();
    await expect(heading(page)).toHaveText("This link isn't complete");
  }
  await new Visit(server).answer("preview", null, gone);
  await page.goto("about:blank");
  await page.goto(`/call/guest#${code}`);
  await expect(heading(page)).toHaveText("This guest link isn't available");
  await expect(heading(page)).toBeFocused();
});

test("an invitation isn't lost while the server can't be reached", async ({ page, server }) => {
  const visit = new Visit(server);
  await visit.opens();
  await visit.is("pending");
  const discovery = "**/.well-known/aulora-v2.json";
  let isThere = false;
  await page.route(discovery, (route) => (isThere ? route.continue() : route.abort()));
  await page.goto(`/call/guest#${code}`);
  await expect(heading(page)).toHaveText("The server can't be reached");
  expect(page.url()).not.toContain("agu_");
  // Still not there, and somebody tries both ways.
  await button(page, "Try again").click();
  await expect(heading(page)).toHaveText("The server can't be reached");
  await page.reload();
  await expect(heading(page)).toHaveText("The server can't be reached");
  isThere = true;
  await button(page, "Try again").click();
  await expect(heading(page)).toHaveText("Roof repairs");
  // The form outlives a reload too. Once the code was used, nothing has it any more.
  await page.reload();
  await expect(heading(page)).toHaveText("Roof repairs");
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  const kept = await page.evaluate(() => Object.keys(sessionStorage).sort());
  expect(kept).toEqual([
    "aulora.guest",
    "aulora.guest.background",
    "aulora.guest.browser",
    "aulora.guest.link",
  ]);
  // Only enough of it to know the same link again.
  const link = await page.evaluate(() => sessionStorage.getItem("aulora.guest.link"));
  expect(link).toHaveLength(8);
});

test("the pages for a guest have names, an outline, room, and a way through by keys", async ({
  page,
  server,
  browserName,
}) => {
  const visit = new Visit(server);
  const own = page.viewportSize();
  const look = async (name) => {
    const found = await shape(page, "main");
    expect.soft(await nameless(page), `${name}: without a name`).toEqual([]);
    expect.soft(found.twice, `${name}: the same ID twice`).toEqual([]);
    expect.soft(found.h1, `${name}: one heading of the first level`).toBe(1);
    expect.soft(found.jumps, `${name}: no level of the outline is left out`).toEqual([]);
    expect.soft(found.small, `${name}: targets below 24 pixels`).toEqual([]);
    await page.setViewportSize({ width: 320, height: 640 });
    expect.soft(await tooWide(page, "main"), `${name}, 320 pixels wide`).toEqual([]);
    await page.setViewportSize(own);
    await page.evaluate(() => document.documentElement.style.setProperty("font-size", "200%"));
    expect.soft(await tooWide(page, "main"), `${name}, text at 200%`).toEqual([]);
    await page.evaluate(() => document.documentElement.style.removeProperty("font-size"));
    // A phone has no Tab key. Safari leaves links out unless somebody has it set otherwise.
    const key = browserName === "webkit" ? "Alt+Tab" : "Tab";
    if (!phone()) expect.soft(await walk(page, "main", key), `${name}, by keys`).toEqual([]);
  };
  await visit.opens();
  await visit.is("pending");
  await open(page);
  await look("the form");
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await look("the lobby");
  await visit.admits([ada, person("u-1", "Mira Solen")]);
  await expect(button(page, "Leave")).toBeVisible();
  await look("the call");
});

test("a guest gives a name, waits and is let in", async ({ page, server }) => {
  const visit = new Visit(server);
  await visit.opens();
  await visit.is("pending");
  await open(page);
  await button(page, "Ask to join").click();
  await expect(field(page, "Your name")).toBeFocused();
  await expect(field(page, "Your name")).toHaveAccessibleDescription(/Enter your name/);
  expect(await visit.sent("knock")).toEqual([]);
  await field(page, "Your name").fill("  Ada ");
  await field(page, "Company or role").fill("Lovelace  Roofing");
  await field(page, "Company or role").press("Enter");
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await expect(page.getByRole("status")).toContainText("Ada, someone in the call");
  const [knock] = await visit.sent("knock");
  expect(knock.args).toMatchObject({ code, name: "Ada", affiliation: "Lovelace Roofing" });
  expect(knock.bearer).toMatch(/^Bearer ags_[0-9a-f]{64}$/);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  const tiles = page.getByRole("list", { name: "In the call" }).getByRole("listitem");
  await expect(tiles).toHaveText([/Mira Solen/, /Ada \(you\)/]);
  // Each request proves itself with the same secret.
  const watched = await visit.sent("watch");
  expect(new Set(watched.map(({ bearer }) => bearer))).toEqual(new Set([knock.bearer]));
});

test("a call that hasn't started says when it does", async ({ page, server }) => {
  const visit = new Visit(server);
  const starts = Date.now() + 3_600_000;
  await visit.opens({ open: false, startsAt: starts, opensAt: starts - 300_000 });
  await open(page);
  const submit = button(page, "Ask to join");
  await expect(page.getByText(/The call hasn't started yet\. It starts .* and opens/)).toBeVisible();
  await expect(submit).toHaveAttribute("aria-disabled", "true");
  await field(page, "Your name").fill("Ada");
  await submit.click({ force: true });
  expect(await visit.sent("knock")).toEqual([]);
  // The page notices by itself, and keeps what was typed.
  await visit.opens();
  await expect(submit).toHaveAttribute("aria-disabled", "false", { timeout: 20_000 });
  await expect(field(page, "Your name")).toHaveValue("Ada");
});

test("a request that the server refuses can be sent again", async ({ page, server }) => {
  const visit = new Visit(server);
  await visit.opens();
  await visit.is("pending");
  const message = "Too many people are waiting to join. Try again in a moment.";
  await visit.answer("knock", null, { code: "conflict", message });
  await open(page);
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(page.getByRole("alert").filter({ hasText: message })).toBeVisible();
  await visit.answer("knock", null);
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  // A lost answer does no harm, because it is the same request.
  const secrets = (await visit.sent("knock")).map(({ bearer }) => bearer);
  expect(secrets).toEqual([secrets[0], secrets[0]]);
});

test("a visit survives a reload, and is forgotten at its end", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await page.reload();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await visit.is("left");
  await expect(heading(page)).toHaveText("The call has ended for you");
  const kept = await page.evaluate(() => Object.keys(sessionStorage));
  expect(kept).toEqual(["aulora.guest.browser"]);
});

test("another invitation in the same tab asks before it takes the place of the first", async ({
  page,
  server,
}) => {
  const visit = new Visit(server);
  const other = `agu_${"b".repeat(64)}`;
  const asks = "You opened another invitation";
  await ask(page, visit);
  await visit.opens({ title: "Garden plans" });
  // In the address bar, where the page stays.
  await page.goto(`/call/guest#${other}`);
  await expect(heading(page)).toHaveText(asks);
  expect(page.url()).not.toContain("agu_");
  // Whoever loads the page again has answered nothing yet.
  await page.reload();
  await expect(heading(page)).toHaveText(asks);
  await button(page, "Stay with the one before").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  expect(await visit.sent("leave")).toEqual([]);
  // And who has answered isn't asked again.
  await page.reload();
  await expect(heading(page)).toHaveText("Waiting to be let in");

  // From a mail that was open in this tab.
  await page.goto("about:blank");
  await page.goto(`/call/guest#${other}`);
  await expect(heading(page)).toHaveText(asks);
  await button(page, "Open the new one").click();
  await expect(heading(page)).toHaveText("Garden plans");
  expect(await visit.sent("leave")).toHaveLength(1);
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  expect((await visit.sent("knock")).map(({ args }) => args.code)).toEqual([code, other]);

  // The same one again goes on with the visit, and one that is over is in nobody's way.
  await page.goto("about:blank");
  await page.goto(`/call/guest#${other}`);
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await page.goto("about:blank");
  await visit.is("left");
  await page.goto(`/call/guest#${code}`);
  await expect(heading(page)).toHaveText("Garden plans");
});

test("half an invitation is no way back into the visit before", async ({ page, server }) => {
  const visit = new Visit(server);
  const half = "/call/guest#agu_0123";
  await ask(page, visit);
  // In the address bar, and then from a mail that was open in this tab.
  await page.goto(half);
  await expect(heading(page)).toHaveText("This link isn't complete");
  expect(page.url()).not.toContain("agu_");
  // Loading the page again answers nothing.
  await page.reload();
  await expect(heading(page)).toHaveText("This link isn't complete");
  await page.goto("about:blank");
  await page.goto(half);
  await expect(heading(page)).toHaveText("This link isn't complete");
  await button(page, "Go back to the one before").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  expect(await visit.sent("leave")).toEqual([]);
  await page.reload();
  await expect(heading(page)).toHaveText("Waiting to be let in");

  // The whole one counts, also after half of it.
  await page.goto(half);
  await expect(heading(page)).toHaveText("This link isn't complete");
  await visit.opens({ title: "Garden plans" });
  await page.goto(`/call/guest#agu_${"b".repeat(64)}`);
  await expect(heading(page)).toHaveText("You opened another invitation");
  await button(page, "Stay with the one before").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");

  // Nobody is asked about a visit that is over.
  await page.goto("about:blank");
  await visit.is("left");
  await page.goto(half);
  await expect(heading(page)).toHaveText("This link isn't complete");
  await expect(button(page, "Go back to the one before")).toHaveCount(0);
});

test("nobody is heard or seen again only because the page was loaded again", async ({
  page,
  server,
}) => {
  await page.addInitScript(() => {
    window.asked = [];
    if (!navigator.mediaDevices) return;
    // Not on the object itself: nobody holds that, so WebKit may make a new one.
    Object.defineProperty(MediaDevices.prototype, "getUserMedia", {
      value: (options) => {
        window.asked.push(...Object.keys(options));
        return Promise.reject(new DOMException("no", "NotAllowedError"));
      },
    });
  });
  const visit = new Visit(server);
  await visit.opens();
  await visit.is("pending");
  await open(page);
  const devices = page.getByRole("region", { name: "Camera and microphone" });
  await devices.getByRole("checkbox", { name: /microphone on/ }).uncheck();
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await page.reload();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  const mute = button(page, "Mute");
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  await expect(button(page, "Camera")).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.asked)).toEqual([]);
  await expect
    .poll(async () => (await visit.sent("media")).at(-1)?.args)
    .toMatchObject({ muted: true, camera: false });
  if (!(await page.evaluate(() => Boolean(navigator.mediaDevices)))) return;
  await mute.click();
  await expect.poll(() => page.evaluate(() => window.asked)).toEqual(["audio"]);

  // Also for somebody who was heard: they say again that they want to be.
  await page.reload();
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.asked)).toEqual([]);
});

test("each end of a visit has its own words", async ({ page, server }) => {
  const visit = new Visit(server);
  for (const [status, title, again] of [
    ["denied", "You weren't let in", true],
    ["expired", "Your request expired", true],
    ["removed", "You were removed from the call", false],
    ["displaced", "Another call has begun here", false],
    ["putOut", "You were taken out of the call", true],
  ]) {
    await page.goto("about:blank");
    await ask(page, visit);
    await visit.is(status);
    await expect(heading(page)).toHaveText(title);
    await expect(button(page, "Ask again")).toHaveCount(again ? 1 : 0);
  }
});

test("whoever was taken out can ask again while their link works", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.is("putOut");
  await button(page, "Ask again").click();
  await expect(heading(page)).toHaveText("Roof repairs");

  await page.goto("about:blank");
  await ask(page, visit);
  // It ended together with the membership of whoever made it.
  await visit.answer("preview", null, gone);
  const asked = async () => (await visit.sent("preview")).length;
  const before = await asked();
  await visit.is("putOut");
  await expect(heading(page)).toHaveText("You were taken out of the call");
  await expect(page.getByText("if your link still works")).toBeVisible();
  await expect.poll(asked).toBeGreaterThan(before);
  await expect(button(page, "Ask again")).toHaveCount(0);
});

test("whoever wasn't let in can ask again, as somebody new", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.is("denied");
  await button(page, "Ask again").click();
  await visit.is("pending");
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  const [first, second] = await visit.sent("knock");
  expect(second.bearer).not.toBe(first.bearer);
  // The server keeps somebody out by this name, whom it removed.
  expect(second.args.client).toBe(first.args.client);
  await button(page, "Stop waiting").click();
  await expect(button(page, "Ask to join")).toBeVisible();
  expect(await visit.sent("leave")).toHaveLength(1);
});

test("in the call a guest sees who is there and leaves", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  const bar = page.getByRole("region", { name: "Call", exact: true });
  await expect(bar).toContainText("2 people");
  await expect(heading(page)).toHaveText("Roof repairs");
  const mute = button(page, "Mute");
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await mute.press("Enter");
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(async () => (await visit.sent("media")).at(-1)?.args)
    .toMatchObject({ muted: true });
  // Somebody shares, and somebody mutes the guest.
  const media = { muted: false, deafened: false, camera: false, sharing: true };
  await visit.admits([
    person("ana-1", "Mira Solen", { media }),
    { ...ada, silenced: true },
  ]);
  await expect(page.locator(".seat.front")).toContainText("Mira Solen's screen");
  await expect(mute).toBeHidden();
  await expect(page.getByRole("listitem").filter({ hasText: "Ada" })).toContainText(
    "Muted by a moderator",
  );
  await button(page, "Leave").click();
  await expect(heading(page)).toHaveText("The call has ended for you");
  expect(await visit.sent("leave")).toHaveLength(1);
});

test("a guest who may speak again is still muted", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  const mute = button(page, "Mute");
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await visit.admits([person("ana-1", "Mira Solen"), { ...ada, silenced: true }]);
  await expect(mute).toBeHidden();
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  await expect(mute).toHaveAttribute("aria-pressed", "true");
  // The same without the right itself, which they never had to lose by a moderator.
  await mute.click();
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await visit.admits([person("ana-1", "Mira Solen"), ada], { rights: { ...rights, speak: false } });
  await expect(mute).toBeHidden();
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  await expect(mute).toHaveAttribute("aria-pressed", "true");
});

test("only a mouse that somebody moves keeps the stage as it is", async ({
  page,
  server,
}, { project }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  const stage = page.getByRole("list", { name: "In the call" });
  const tiles = stage.getByRole("listitem");
  await expect(tiles).toHaveCount(2);
  // What a browser says when the stage is drawn under a mouse at rest.
  await stage.dispatchEvent("pointerenter", { pointerType: "mouse" });
  const media = { muted: false, deafened: false, camera: false, sharing: true };
  const mira = person("ana-1", "Mira Solen", { media });
  await visit.admits([mira, ada]);
  await expect(page.locator(".seat.front")).toContainText("Mira Solen's screen");
  await expect(tiles).toHaveCount(3);
  if (project.use.hasTouch) return;
  await page.mouse.move(0, 0);
  await tiles.last().hover();
  await visit.admits([mira, ada, person("cleo-1", "Cleo Hart")]);
  const news = button(page, "Show who and what is new");
  await expect(news).toBeVisible();
  await expect(tiles).toHaveCount(3);
  await page.mouse.move(0, 0);
  await expect(tiles).toHaveCount(4);
  await expect(news).toBeHidden();
});

test("a transcript is announced, and a voice can stay out of it", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada], { transcript: "t" });
  const notice = page.getByRole("status").filter({ hasText: "being transcribed" });
  await expect(notice).toContainText("What you say is written down");
  const out = button(page, "Keep my voice out");
  await expect(out).toHaveAttribute("aria-pressed", "false");
  await out.click();
  await expect(notice).toContainText("without your voice");
  await expect(out).toHaveAttribute("aria-pressed", "true");
  const told = async () => (await visit.sent("opt-out")).map(({ args }) => args);
  await expect.poll(told).toEqual([{ transcript: "t", out: true }]);
});

test("the notice of a transcript has to be seen before it counts", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  // As if another tab were in front.
  const hide = (hidden) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    }, hidden);
  await hide(true);
  await visit.admits([person("ana-1", "Mira Solen"), ada], { transcript: "t" });
  const notice = page.getByRole("status").filter({ hasText: "being transcribed" });
  await expect(notice).toContainText("What you say is written down");
  await page.waitForTimeout(4_500);
  await expect(notice).toContainText("What you say is written down");
  const seen = Date.now();
  await hide(false);
  await expect(notice).not.toContainText("What you say is written down");
  expect(Date.now() - seen).toBeGreaterThanOrEqual(2_900);
});

test("the notice of a transcript stays in sight, or doesn't count", async ({ page, server }) => {
  const visit = new Visit(server);
  await ask(page, visit);
  await page.setViewportSize({ width: 360, height: 640 });
  const people = Array.from({ length: 12 }, (_, at) => person(`p-${at}`, `Person ${at}`));
  await visit.admits([...people, ada]);
  const tiles = page.getByRole("list", { name: "In the call" }).getByRole("listitem");
  await expect(tiles).toHaveCount(13);
  // They look at whoever is last. Then somebody starts a transcript.
  const down = () => page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
  await down();
  await visit.admits([...people, ada], { transcript: "t" });
  const notice = page.getByRole("status").filter({ hasText: "being transcribed" });
  await expect(notice).toContainText("What you say is written down");
  await expect(notice).toBeInViewport({ ratio: 0.9 });
  await expect(notice).not.toContainText("What you say is written down");

  // Even if it could be scrolled away, it would have to come back first.
  await notice.evaluate((node) => (node.style.position = "static"));
  await down();
  await visit.admits([...people, ada], { transcript: "u" });
  await expect(notice).toContainText("What you say is written down");
  await expect(notice).not.toBeInViewport();
  await page.waitForTimeout(4_500);
  await expect(notice).toContainText("What you say is written down");
  await page.evaluate(() => window.scrollTo(0, 0));
  await expect(notice).not.toContainText("What you say is written down");
});

test("whoever is let in isn't trapped while the call can't be loaded", async ({ page, server }) => {
  const visit = new Visit(server);
  let isThere = false;
  await page.route(/guest-part-(?!cover)/, (route) => (isThere ? route.continue() : route.abort()));
  const failed = page.getByRole("status").filter({ hasText: "couldn't be loaded" });
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  await expect(heading(page)).toHaveText("You were let in");
  await expect(failed).toBeVisible();
  // They can go.
  await button(page, "Leave").click();
  await expect(heading(page)).toHaveText("The call has ended for you");
  expect(await visit.sent("leave")).toHaveLength(1);
  // What happens in the call is heard.
  await page.goto("about:blank");
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  await expect(failed).toBeVisible();
  await visit.is("removed");
  await expect(heading(page)).toHaveText("You were removed from the call");
  // And once it is there, they are in, with everybody who has come meanwhile.
  await page.goto("about:blank");
  await ask(page, visit);
  await visit.admits([person("ana-1", "Mira Solen"), ada]);
  await expect(failed).toBeVisible();
  await visit.admits([person("ana-1", "Mira Solen"), ada, person("cleo-1", "Cleo Hart")]);
  isThere = true;
  const bar = page.getByRole("region", { name: "Call", exact: true });
  await expect(bar).toContainText("3 people");
});

test("the devices are only opened when the guest asks for it", async ({ page, server }) => {
  const visit = new Visit(server);
  await visit.opens();
  await page.addInitScript(() => {
    window.asked = [];
    if (!navigator.mediaDevices) return;
    // Not on the object itself: nobody holds that, so WebKit may make a new one.
    Object.defineProperty(MediaDevices.prototype, "getUserMedia", {
      value: (options) => {
        window.asked.push(Object.keys(options));
        return Promise.reject(new DOMException("no", "NotAllowedError"));
      },
    });
  });
  await open(page);
  const devices = page.getByRole("region", { name: "Camera and microphone" });
  await expect(devices.getByRole("checkbox", { name: /microphone on/ })).toBeChecked();
  await expect(devices.getByRole("checkbox", { name: /camera on/ })).not.toBeChecked();
  if (!(await page.evaluate(() => Boolean(navigator.mediaDevices)))) return;
  expect(await page.evaluate(() => window.asked)).toEqual([]);
  await button(page, "Check camera and microphone").click();
  await expect(devices.getByRole("alert")).toContainText("doesn't let Aulora use the microphone");
  expect(await page.evaluate(() => window.asked.flat())).toEqual(["audio"]);
});

test("a guest sees their own picture before anybody else does, and can hide their room", async ({
  page,
  server,
}) => {
  const visit = new Visit(server);
  await visit.opens();
  await visit.is("pending");
  await page.addInitScript(() => {
    if (!("MediaStream" in window && navigator.mediaDevices)) return;
    window.films = [];
    window.asked = [];
    // Not on the object itself: nobody holds that, so WebKit may make a new one.
    Object.defineProperty(MediaDevices.prototype, "getUserMedia", {
      value: async (options) => {
        window.asked.push(...Object.keys(options));
        const canvas = document.createElement("canvas");
        canvas.getContext("2d").fillRect(0, 0, 9, 9);
        const stream = canvas.captureStream();
        window.films.push(...stream.getTracks());
        return stream;
      },
    });
  });
  await open(page);
  const devices = page.getByRole("region", { name: "Camera and microphone" });
  const camera = devices.getByRole("checkbox", { name: "Join with my camera on" });
  await expect(camera).not.toBeChecked();
  if (!(await page.evaluate(() => "films" in window))) return;
  const films = () =>
    page.evaluate(() => window.films.filter(({ readyState }) => readyState === "live").length);
  const own = devices.getByRole("img", { name: "Your camera, which nobody else sees yet" });
  await camera.check();
  await expect(own).toBeVisible();
  // They have turned on only that.
  expect(await page.evaluate(() => window.asked)).toEqual(["video"]);
  expect(await films()).toBe(1);

  // What covers a room is a file that only they load.
  const behind = devices.getByRole("combobox", { name: /^Behind me/ });
  await expect(behind).toHaveValue("room");
  await page.route(/guest-part-cover/, (route) => route.abort());
  await behind.selectOption("My room, blurred");
  await expect(devices.getByText(/^Your background can’t be covered right now/)).toBeVisible();
  await expect(own).toBeHidden();
  expect(await films()).toBe(0);
  await behind.selectOption("My room, as it is");
  await expect(own).toBeVisible();

  // The camera is free again before the call begins.
  await field(page, "Your name").fill("Ada");
  await button(page, "Ask to join").click();
  await expect(heading(page)).toHaveText("Waiting to be let in");
  await expect.poll(films).toBe(0);
});
