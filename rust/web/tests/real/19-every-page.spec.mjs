// What every page of the client has to keep, so that a new one can't forget it: names for
// everything that can be used, an outline, room for large text and narrow pages, targets that
// a finger hits, and the keyboard. Each finding says its page. Nothing stops at the first one.
import { randomUUID } from "node:crypto";
import { composer, expect, heading, phone, test, view } from "./people.mjs";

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
  ...["", "/appearance", "/servers", "/log"].map((group) => [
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

/** One of everything, with names as long as people make them. */
async function furnished(owner, newChannel) {
  const long = "Wettersteinhüttenverwaltungsgemeinschaft";
  const id = randomUUID().slice(0, 8);
  for (const addon of ["kanban", "notes"]) await owner.run("access.set_addon", { addon, enabled: true });
  const channel = await newChannel("every-page");
  const root = await owner.say(channel, `${long} https://example.test/${"path".repeat(20)}`);
  await owner.say(channel, "A reply", { thread: root.id });
  const board = await owner.run("board.create", { name: `${long} ${id}` });
  const card = await owner.run("board.create_card", { board, column: "todo", title: long });
  const body = `# ${long}\n\n- [ ] ${long}\n\n\`\`\`\n${"wide ".repeat(40)}\n\`\`\``;
  const note = await owner.run("notes.create", { title: `${long} ${id}`, body });
  return { channel, root: root.id, board, card, note, user: owner.user };
}

/** Goes to a page and waits until nothing on it is still coming. */
async function arrive(page, path) {
  await page.goto(path);
  await expect(heading(page)).not.toBeEmpty();
  await expect(view(page).getByText("Loading…")).toHaveCount(0, { timeout: 20_000 });
}

/** Runs in the page: what sticks out to the side, and by how much. */
function tooWide() {
  const root = document.documentElement;
  const found = [];
  if (root.scrollWidth > root.clientWidth + 1) found.push(`the page by ${root.scrollWidth - root.clientWidth}`);
  const view = document.querySelector("[data-view]:not([inert])");
  if (view && view.scrollWidth > view.clientWidth + 1) {
    // Names whatever reaches furthest, unless it scrolls by itself.
    const edge = view.getBoundingClientRect().right;
    const scrolls = (one) => {
      for (let up = one.parentElement; up && up !== view; up = up.parentElement) {
        if (["auto", "scroll", "hidden", "clip"].includes(getComputedStyle(up).overflowX)) return true;
      }
      return false;
    };
    const out = [...view.querySelectorAll("*")].filter(
      (one) => one.getBoundingClientRect().right > edge + 1 && !scrolls(one),
    );
    const last = out.at(-1);
    found.push(`the view by ${view.scrollWidth - view.clientWidth}: <${last?.localName} class="${last?.className}">`);
  }
  return found;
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
    // What a screen reader gets. Something to use without a name has nothing behind its role.
    const tree = await page.locator("body").ariaSnapshot();
    const nameless = tree
      .split("\n")
      .filter((line) =>
        /^\s*- (button|link|textbox|searchbox|checkbox|radio|combobox|slider|switch|tab|menuitem|img|dialog|region|form)( \[[^\]]*\])*:?\s*$/.test(line),
      );
    expect.soft(nameless, `${name}: without a name`).toEqual([]);
    const found = await page.evaluate(() => {
      const seen = (one) => one.checkVisibility({ visibilityProperty: true }) && !one.closest("[inert]");
      const ids = [...document.querySelectorAll("[id]")].map((one) => one.id);
      const levels = [...document.querySelectorAll("[data-view]:not([inert]) :is(h1, h2, h3, h4)")]
        .filter((one) => seen(one) && !one.closest("dialog, .document-text, .text"))
        .map((one) => Number(one.localName[1]));
      const small = [...document.querySelectorAll("button, [role=button], a[href], summary")]
        .filter((one) => seen(one) && getComputedStyle(one).display !== "inline")
        .map((one) => [one, one.getBoundingClientRect()])
        // The rule of WCAG 2.2 for the level AA.
        .filter(([one, box]) => box.width > 0 && (box.width < 24 || box.height < 24) && !one.matches(".link, .skip"))
        .map(([one, box]) => `${one.textContent.trim().slice(0, 30)} ${Math.round(box.width)}×${Math.round(box.height)}`);
      return {
        twice: [...new Set(ids.filter((id, at) => ids.indexOf(id) !== at))],
        h1: levels.filter((level) => level === 1).length,
        jumps: levels.filter((level, at) => level > (levels[at - 1] ?? 0) + 1),
        small,
        language: document.documentElement.lang,
        title: document.title,
      };
    });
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
    expect.soft(await page.evaluate(tooWide), `${name}, 320 pixels wide`).toEqual([]);
    await page.setViewportSize(own);
    // What a larger text in the browser's settings does.
    await page.evaluate(() => document.documentElement.style.setProperty("font-size", "200%"));
    expect.soft(await page.evaluate(tooWide), `${name}, text at 200%`).toEqual([]);
  }
});

test("the keyboard gets through every page, and always sees where it is", async ({
  owner,
  newChannel,
  browserName,
}) => {
  test.skip(phone(), "A phone has no Tab key.");
  test.setTimeout(240_000);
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
    await page.evaluate(() => {
      document.getElementById("view").focus();
      window.stops = new Set();
      window.last = undefined;
    });
    const problems = [];
    let reached = false;
    for (let step = 0; step < 25; step++) {
      await page.keyboard.press(key);
      const stop = await page.evaluate(async () => {
        const one = document.activeElement;
        if (!one || one === document.body) return { out: true };
        // A field for a date has several stops of its own.
        if (window.last === one) return { same: true };
        if (window.stops.has(one)) return { again: true };
        window.last = one;
        // The browser scrolls to it with one of the next frames.
        for (let frame = 0; frame < 2; frame++) await new Promise((done) => requestAnimationFrame(done));
        window.stops.add(one);
        const box = one.getBoundingClientRect();
        const style = getComputedStyle(one);
        const about = `<${one.localName}> ${(one.getAttribute("aria-label") ?? one.textContent).trim().slice(0, 40)}`;
        return {
          about,
          inside: !!one.closest("[data-view]"),
          onScreen: box.bottom > 0 && box.right > 0 && box.top < innerHeight && box.left < innerWidth,
          marked: style.outlineStyle !== "none" || style.boxShadow !== "none",
        };
      });
      // Round once, or out of the page into the browser's own controls.
      if (stop.out || stop.again) break;
      if (stop.same) continue;
      if (!stop.onScreen) problems.push(`${stop.about} isn't on screen`);
      if (!stop.marked) problems.push(`${stop.about} has no mark`);
      reached ||= stop.inside;
    }
    // Whether something in the view itself can be reached, if there is anything.
    const usable = await view(page).locator("a[href], button, input, textarea, select").count();
    if (usable > 0 && !reached) problems.push("Tab never came into the view");
    expect.soft(problems, name).toEqual([]);
  }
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
  const context = await browser.newContext({
    ...contextOptions,
    reducedMotion: "reduce",
    storageState: await owner.context.storageState(),
  });
  const page = await context.newPage();
  await arrive(page, "/board");
  const moving = await page.evaluate(() =>
    [...document.querySelectorAll("*")]
      .map((one) => getComputedStyle(one))
      .filter((style) => /[1-9]/.test(style.transitionDuration) || style.animationName !== "none").length,
  );
  expect(moving).toBe(0);
  await context.close();
});
