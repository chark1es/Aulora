// What every page of the client has to keep, so that a new one can't forget it: names for
// everything that can be used, an outline, room for large text and narrow pages, targets that
// a finger hits, and the keyboard. Each finding says its page. Nothing stops at the first one.
import { randomUUID } from "node:crypto";
import { nameless, shape, tooWide, walk } from "../pages.mjs";
import { composer, expect, heading, phone, stage, test, view } from "./people.mjs";

/** The view on screen. */
const VIEW = "[data-view]:not([inert])";

const PAGES = [
  ["the start page", () => "/chat"],
  ["a channel", ({ channel }) => `/chat/${channel}`],
  ["a thread", ({ channel, root }) => `/chat/${channel}/thread/${root}`],
  ["people", () => "/people"],
  ["a person", ({ user }) => `/people/${user}`],
  ["boards", () => "/board"],
  ["a board", ({ board }) => `/board/${board}`],
  ["a card", ({ board, card }) => `/board/${board}/card/${card}`],
  ["notes", () => "/notes"],
  ["a note", ({ note }) => `/notes/${note}`],
  ["the history of a note", ({ note }) => `/notes/${note}/history`],
  ["files", () => "/drive"],
  ["a file", ({ file }) => `/drive/${file}`],
  ["for you", () => "/for-you"],
  ["a voice channel", ({ voice }) => `/chat/${voice}`],
  ["meetings", () => "/meetings"],
  ["a meeting", ({ meeting }) => `/meetings/${meeting}`],
  ["a call that isn't there", () => "/calls/nothing"],
  ["the calendar", () => "/calendar"],
  ["GitHub", () => "/github"],
  ...["", "/appearance", "/servers", "/log", "/connections", "/notifications", "/sound"].map((group) => [
    `settings${group}`,
    () => `/settings${group}`,
  ]),
  ...[
    "workspace",
    "features",
    "channels",
    "roles",
    "invites",
    "bans",
    "audit",
    "webhooks",
    "bots",
    "bot-tokens",
    "server",
    "storage",
    "variables",
    "mail",
    "sign-in",
    "backups",
    "updates",
    "license",
  ].map((page) => [`administration, ${page}`, () => `/admin/${page}`]),
  ["an address that leads nowhere", () => "/nowhere"],
];

/** What a test here has made and switched on, and the next ones shouldn't find. */
let made = null;
test.afterEach(async ({ owner }) => {
  if (!made) return;
  const { meeting, addons } = made;
  made = null;
  if (meeting) await owner.run("meetings.cancel", { meeting });
  for (const addon of addons) await owner.run("access.set_addon", { addon, enabled: false });
});

async function switchOn(owner, addons) {
  const { addons: on } = await owner.ask("access.settings");
  made = { addons: addons.filter((addon) => !on.includes(addon)) };
  for (const addon of addons) await owner.run("access.set_addon", { addon, enabled: true });
}

/** One of everything, with names as long as people make them. */
async function furnished(owner, newChannel) {
  const long = "Wettersteinhüttenverwaltungsgemeinschaft";
  const id = randomUUID().slice(0, 8);
  const addons = ["kanban", "notes", "scheduledCalls", "guestCalls", "github", "calendar"];
  await switchOn(owner, addons);
  // Without LiveKit nobody can join, and the pages are all there.
  await stage(owner.context, "calls", { on: true });
  const channel = await newChannel("every-page");
  const root = await owner.say(channel, `${long} https://example.test/${"path".repeat(20)}`);
  await owner.say(channel, "A reply", { thread: root.id });
  const board = await owner.run("board.create", { name: `${long} ${id}` });
  const card = await owner.run("board.create_card", { board, column: "todo", title: long });
  const body = `# ${long}\n\n- [ ] ${long}\n\n\`\`\`\n${"wide ".repeat(40)}\n\`\`\``;
  const note = await owner.run("notes.create", { title: `${long} ${id}`, body });
  const kind = { kind: "voice", name: `every-room-${id}`, private: false, members: [] };
  const voice = await owner.run("access.create_channel", kind);
  const meeting = await owner.run("meetings.create", {
    title: long,
    startsAt: Date.now() + 3 * 60 * 60 * 1000,
    durationMinutes: 45,
    channel: voice,
    inviteOnly: true,
  });
  made.meeting = meeting;
  const file = randomUUID().replaceAll("-", "");
  await owner.post("/v2/files/new", {
    file,
    once: { save: randomUUID(), epoch: Date.now() },
    name: `${long} ${id}.docx`,
    format: "docx",
    place: { kind: "private" },
    people: [],
  });
  return { channel, root: root.id, board, card, note, voice, meeting, file, user: owner.user };
}

/** Goes to a page and waits until nothing on it is still coming. */
async function arrive(page, path) {
  await page.goto(path);
  await expect(heading(page)).not.toBeEmpty();
  await expect(view(page).getByText("Loading…")).toHaveCount(0, { timeout: 20_000 });
}

test("every page has names, an outline and targets that a finger hits", async ({
  owner,
  newChannel,
}) => {
  test.setTimeout(240_000);
  const things = await furnished(owner, newChannel);
  const page = await owner.open("/chat");
  for (const [name, path] of PAGES) {
    await arrive(page, path(things));
    expect.soft(await nameless(page), `${name}: without a name`).toEqual([]);
    const found = await shape(page, VIEW);
    expect.soft(found.twice, `${name}: the same ID twice`).toEqual([]);
    expect.soft(found.h1, `${name}: one heading of the first level`).toBe(1);
    expect.soft(found.jumps, `${name}: no level of the outline is left out`).toEqual([]);
    expect.soft(found.small, `${name}: targets below 24 pixels`).toEqual([]);
    expect.soft(found.language, name).toBe("en");
    expect.soft(found.title, name).toMatch(/. · Aulora$/);
  }
});

test("every page fits a narrow screen, and text of twice the size", async ({ owner, newChannel }) => {
  test.setTimeout(240_000);
  const things = await furnished(owner, newChannel);
  const page = await owner.open("/chat");
  const own = page.viewportSize();
  for (const [name, path] of PAGES) {
    // As wide as WCAG asks for, which is also a page at 400% on a desktop.
    await page.setViewportSize({ width: 320, height: 640 });
    await arrive(page, path(things));
    expect.soft(await tooWide(page, VIEW), `${name}, 320 pixels wide`).toEqual([]);
    await page.setViewportSize(own);
    // What a larger text in the browser's settings does.
    await page.evaluate(() => document.documentElement.style.setProperty("font-size", "200%"));
    expect.soft(await tooWide(page, VIEW), `${name}, text at 200%`).toEqual([]);
  }
});

test("the keyboard gets through every page, and always sees where it is", async ({
  owner,
  newChannel,
  browserName,
}) => {
  test.skip(phone(), "A phone has no Tab key.");
  test.setTimeout(600_000);
  const things = await furnished(owner, newChannel);
  const page = await owner.open("/chat");
  // Safari leaves links out unless somebody has it set otherwise.
  const key = browserName === "webkit" ? "Alt+Tab" : "Tab";
  // The list of channels can be long, so the first stop leads past it.
  await arrive(page, "/chat");
  await page.evaluate(() => document.activeElement?.blur());
  await page.keyboard.press(key);
  await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused();
  for (const [name, path] of PAGES) {
    await arrive(page, path(things));
    expect.soft(await walk(page, VIEW, key), name).toEqual([]);
  }
});

test("the keyboard doesn't stop at the short name of the last icon", async ({ owner, browserName }) => {
  test.skip(phone(), "A phone has no Tab key.");
  const key = browserName === "webkit" ? "Alt+Tab" : "Tab";
  const page = await owner.open("/chat");
  // Nothing on this page can be used, so the tip is the only thing behind the rail.
  await arrive(page, "/calls/nothing");
  const rail = page.getByRole("navigation", { name: "Aulora" });
  await rail.getByRole("link", { name: "Settings" }).focus();
  await page.keyboard.press(key);
  await expect(rail.getByRole("link", { name: "Admin" })).toBeFocused();
  const tip = page.locator(".tip");
  await expect(tip).toHaveText("Admin");
  await expect(tip).toBeVisible();
  // Firefox stopped here only now and then, so this asks for the cause as well.
  await expect(tip).toHaveCSS("overflow", "visible");
  await page.keyboard.press(key);
  await expect(tip).not.toBeFocused();
});

const WORDS = [
  { language: "Japanese", steps: ["に", "にほ", "にほんご"], text: "日本語" },
  { language: "Chinese", steps: ["n", "ni", "ni hao"], text: "你好" },
  { language: "Korean", steps: ["ㅎ", "하", "한"], text: "한" },
];

test("an input method writes in the composer, and its Enter neither sends nor chooses", async ({
  owner,
  member,
  newChannel,
}) => {
  await member("Theo Park");
  const id = await newChannel("composing");
  const page = await owner.open(`/chat/${id}`);
  const field = composer(page);
  await field.focus();
  /** Types a word as an input method does. The Enter that takes it comes in two ways. */
  const compose = ({ steps, text }) =>
    field.evaluate(
      (area, { steps, text }) => {
        const from = area.selectionStart;
        const fire = (type, data) => area.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
        let length = 0;
        const put = (value) => {
          fire("compositionupdate", value);
          area.setRangeText(value, from, from + length, "end");
          length = value.length;
          const inputType = "insertCompositionText";
          area.dispatchEvent(new InputEvent("input", { data: value, inputType, isComposing: true, bubbles: true }));
        };
        fire("compositionstart", "");
        for (const step of [...steps, text]) put(step);
        const enter = { key: "Enter", code: "Enter", keyCode: 229, bubbles: true, cancelable: true };
        // Chromium and Firefox send it inside the composition, and WebKit after that.
        area.dispatchEvent(new KeyboardEvent("keydown", { ...enter, isComposing: true }));
        fire("compositionend", text);
        area.dispatchEvent(new KeyboardEvent("keydown", enter));
      },
      { steps, text },
    );
  let expected = "";
  for (const word of WORDS) {
    await compose(word);
    expected += word.text;
    await expect(field, word.language).toHaveValue(expected);
  }
  // With names on offer, that Enter isn't for them either.
  await field.fill("@");
  await expect(view(page).getByRole("listbox", { name: "Suggestions" })).toBeVisible();
  await compose({ steps: ["t"], text: "T" });
  await expect(field).toHaveValue("@T");
  await field.fill(expected);
  await field.press("Enter");
  await expect(view(page).getByRole("list", { name: "Messages" }).getByText(expected, { exact: true })).toBeVisible();
  const { messages: held } = await owner.ask("chat.history", { channel: id, from: { type: "newest" } });
  expect(held.map((message) => message.body)).toEqual([expected]);
});

test("nothing moves for somebody who wants less motion", async ({ browser, contextOptions, owner }) => {
  await switchOn(owner, ["kanban"]);
  const context = await browser.newContext({
    ...contextOptions,
    reducedMotion: "reduce",
    storageState: await owner.context.storageState(),
  });
  const page = await context.newPage();
  await arrive(page, "/board");
  await expect(heading(page)).toHaveText("Boards");
  const moving = await page.evaluate(() =>
    [...document.querySelectorAll("*")]
      .map((one) => getComputedStyle(one))
      .filter((style) => /[1-9]/.test(style.transitionDuration) || style.animationName !== "none").length,
  );
  expect(moving).toBe(0);
  await context.close();
});
