// What is loaded after the first screen.
import { SITE, expect, heading, stage, test, titled, view } from "./people.mjs";

const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const failed = (page) => page.getByText(/^This part of Aulora couldn't be loaded/);
/** Names of the parts that this page has asked for. */
const loaded = (page) =>
  page.evaluate(() =>
    performance
      .getEntriesByType("resource")
      .map(({ name }) => /\/part-(\w+)\./.exec(name)?.[1])
      .filter(Boolean),
  );

// Otherwise the service worker has every part, which is tested below.
test.describe("without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("the first screen comes without the parts, and they follow", async ({ owner }) => {
    const page = await owner.open("/chat");
    await expect(heading(page)).toHaveText("Chat");
    // The start page draws only one of them itself.
    const early = await loaded(page);
    expect(early.filter((name) => name !== "threads" && !name.startsWith("chunk_"))).toEqual([]);
    await expect
      .poll(async () => (await loaded(page)).sort())
      .toEqual(expect.arrayContaining(["admin", "people", "settings", "sign_in"]));
    // Now the files can be gone.
    await stage(owner.context, "lose", { file: "part-" });
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
    await expect(heading(page)).toBeFocused();
    await expect(page).toHaveTitle(titled("Settings"));
  });

  test("a part that can't be loaded says so, and can be tried again", async ({ owner }) => {
    await stage(owner.context, "lose", { file: "part-" });
    const page = await owner.open("/chat");
    // The list of threads is in a part, and the channels are there without it.
    await expect(failed(view(page))).toBeVisible();
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(heading(page)).toHaveText("Settings");
    await expect(failed(view(page))).toBeVisible();
    await expect(view(page).getByRole("button", { name: "Reload" })).toBeVisible();
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(failed(view(page))).toBeVisible();
    // The rest of the client goes on.
    await rail(page).getByRole("link", { name: /^Chat/ }).click();
    await expect(heading(page)).toHaveText("Chat");
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
    await expect(failed(view(page))).toHaveCount(0);
    await expect(heading(page)).toBeFocused();
  });

  test("the start page has the theme, which comes with the settings", async ({ owner }) => {
    const page = await owner.open("/nowhere");
    await expect(heading(page)).toHaveText("Page not found");
    await page.getByRole("link", { name: "Go to the start" }).click();
    await expect(heading(page)).toHaveText("Aulora");
    await view(page).getByRole("radio", { name: "Light" }).check();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  });

  test("a group of the settings has its own heading before it is here", async ({ owner }) => {
    await stage(owner.context, "lose", { file: "part-" });
    // A screen reader begins with the heading, so it has to be the right one at once.
    const page = await owner.open("/settings/sound");
    await expect(failed(view(page))).toBeVisible();
    await expect(heading(page)).toHaveText("Sound and camera");
    await page.goto("/settings/appearance");
    await expect(failed(view(page))).toBeVisible();
    await expect(heading(page)).toHaveText("Appearance");
    await expect(page).toHaveTitle(titled("Appearance"));
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(view(page).getByRole("radio", { name: "Light" })).toBeVisible();
    await expect(heading(page)).toHaveText("Appearance");
  });

  test("on a slow connection, one's threads have their place from the beginning", async ({
    owner,
    newChannel,
  }) => {
    const id = await newChannel("slow");
    const root = await owner.say(id, "Who brings the ladder?");
    await owner.say(id, "Theo does", { thread: root.id });
    // First the part is on its way, and then the list.
    const letThrough = [];
    for (const file of [/\/assets\/part-threads\./, /\/v2\/query\/chat\.threads$/]) {
      const gate = new Promise((open) => letThrough.push(open));
      await owner.context.route(file, async (route) => {
        await gate;
        await route.continue();
      });
    }
    const page = await owner.open("/chat");
    const threads = view(page).getByRole("region", { name: "Your threads" });
    await expect(threads.getByRole("heading", { name: "Your threads" })).toBeVisible();
    await expect(threads.getByText("Loading…")).toBeVisible();
    await expect(page.locator(`a[href="/chat/${id}"]:visible`)).toHaveCount(1);
    /** Where everything stands that has to stay there. */
    const places = () =>
      page.evaluate(() => {
        const seen = "[data-view]:not([inert]) :is(h1, h2, .directory a), .pane:not([hidden]) :is(h2, a)";
        const all = [...document.querySelectorAll(seen)].filter((one) => one.checkVisibility());
        return all.map((one) => {
          const { x, y } = one.getBoundingClientRect();
          // A link gets the number of its messages later, which moves nothing.
          const name = one.getAttribute("href") ?? one.textContent.trim();
          return `${name} ${Math.round(x)} ${Math.round(y)}`;
        });
      });
    const words = () => threads.getByText("Loading…").boundingBox();
    const [before, wait] = [await places(), await words()];
    expect(before.some((one) => one.startsWith("Your threads"))).toBe(true);
    const asked = page.waitForRequest(/\/v2\/query\/chat\.threads$/);
    letThrough[0]();
    await asked;
    await expect(threads.getByText("Loading…")).toBeVisible();
    expect(await words()).toEqual(wait);
    expect(await places()).toEqual(before);
    letThrough[1]();
    await expect(threads).toContainText("Who brings the ladder?");
    await expect(threads.getByText("Loading…")).toHaveCount(0);
    expect(await places()).toEqual(before);
  });

  test("a search before its index goes on says so and waits", async ({ owner, newChannel }) => {
    const id = await newChannel("search-early");
    const word = `Lantern${Date.now()}`;
    await owner.say(id, `${word} in the shed`);
    let letThrough;
    const gate = new Promise((open) => (letThrough = open));
    await owner.context.route(/\/assets\/part-threads\./, async (route) => {
      await gate;
      await route.continue();
    });
    // The open channel keeps its own messages in the index.
    const page = await owner.open(`/chat/${id}`);
    await expect(view(page).getByText(`${word} in the shed`)).toBeVisible();
    await view(page).getByRole("button", { name: "Search here" }).click();
    const search = page.getByRole("dialog", { name: "Search in this channel" });
    await search.getByRole("textbox", { name: "Words" }).fill(word);
    await page.keyboard.press("Enter");
    await expect(search.getByText("Getting the search ready…")).toBeVisible();
    letThrough();
    await expect(search.getByRole("article")).toContainText(`${word} in the shed`);
    await expect(search.getByText("Getting the search ready…")).toHaveCount(0);
  });

  test("a search goes on without what fills its index", async ({ owner, newChannel }) => {
    const id = await newChannel("search-old");
    const word = `Kettle${Date.now()}`;
    await owner.say(id, `${word} on the stove`);
    await stage(owner.context, "lose", { file: "part-threads" });
    const page = await owner.open(`/chat/${id}`);
    await expect(view(page).getByText(`${word} on the stove`)).toBeVisible();
    await view(page).getByRole("button", { name: "Search here" }).click();
    const search = page.getByRole("dialog", { name: "Search in this channel" });
    await search.getByRole("textbox", { name: "Words" }).fill(word);
    await page.keyboard.press("Enter");
    await expect(search.getByRole("article")).toContainText(`${word} on the stove`);
    await expect(search.getByText(/^New messages can't be added to the search right now/)).toBeVisible();
  });

  test("a part that was cut off while it was loaded ahead comes when it is needed", async ({
    owner,
  }) => {
    const { context } = owner;
    await stage(context, "lose", { file: "part-settings", cut: true });
    const gone = context.waitForEvent("requestfailed", (one) => one.url().includes("part-settings"));
    const page = await owner.open("/chat");
    await gone;
    await stage(context, "lose");
    await rail(page).getByRole("link", { name: "Settings" }).click();
    // Nobody has to try again by hand.
    await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
    await expect(failed(page)).toHaveCount(0);
  });

  test("nothing that is typed gets lost while a part is on its way", async ({ owner }) => {
    // What the searches show stays away until the test lets it through.
    const letThrough = {};
    for (const part of ["dialogs", "jump"]) {
      const gate = new Promise((open) => (letThrough[part] = open));
      await owner.context.route(new RegExp(`/assets/part-${part}\\.`), async (route) => {
        await gate;
        await route.continue();
      });
    }
    const page = await owner.open("/chat");
    const button = (name) => page.getByRole("button", { name }).filter({ visible: true });
    await button("Search messages").click();
    const search = page.getByRole("dialog", { name: "Search messages" });
    await expect(search.getByRole("textbox", { name: "Words" })).toBeFocused();
    await page.keyboard.type("nobody wrote this");
    await page.keyboard.press("Enter");
    await expect(search.getByText("Loading…")).toBeVisible();
    letThrough.dialogs();
    // It was asked for before anything could show it.
    await expect(search.getByText("Nothing found.")).toBeVisible();
    await expect(search.getByRole("textbox", { name: "Words" })).toHaveValue("nobody wrote this");
    await page.keyboard.press("Escape");
    await expect(search).toHaveCount(0);

    await page.keyboard.press(await button(/^Go to/).getAttribute("aria-keyshortcuts"));
    const jump = page.getByRole("dialog", { name: "Go to" });
    await expect(jump.getByRole("combobox")).toBeFocused();
    await page.keyboard.type("setti");
    letThrough.jump();
    await expect(jump.getByRole("option", { selected: true })).toContainText("Settings");
    await expect(jump.getByRole("combobox")).toHaveValue("setti");
    await page.keyboard.press("Enter");
    await expect(heading(page)).toHaveText("Settings");
  });

  test("a dialog that can't be loaded says so, and the next click opens it", async ({ owner }) => {
    await stage(owner.context, "lose", { file: "part-dialogs" });
    const page = await owner.open("/chat");
    const list = page.getByRole("navigation", { name: "Channels" });
    const button = list.getByRole("button", { name: "New channel" });
    await button.click();
    await expect(failed(page)).toBeVisible();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await stage(owner.context, "lose");
    await button.click();
    const name = page.getByRole("dialog").getByRole("textbox", { name: "Name" });
    await expect(name).toBeFocused();
    // It stays from then on, also without a connection.
    await page.keyboard.press("Escape");
    await stage(owner.context, "lose", { file: "part-" });
    await button.click();
    await expect(name).toBeFocused();
  });

  test("a browser that is too old is told so", async ({ page }) => {
    await page.addInitScript(() => {
      // Safari 15 has none, and is the last one for macOS 10.15.
      delete AbortSignal.timeout;
    });
    await page.goto(SITE);
    await expect(page.getByText(/^This browser is too old for Aulora/)).toBeVisible();
    await expect(page.getByRole("link", { name: "Reload" })).toBeVisible();
  });

  // As while a server is replaced: the page arrives, and its files don't. Each
  // in a new browser, because one that has the files doesn't ask for them.
  for (const [file, text] of [
    ["app-boot.", "This is taking long. Reload the page if nothing happens."],
    [".wasm", "Aulora couldn't be loaded. Check your connection, then reload."],
  ]) {
    test(`a page without ${file} offers to load again`, async ({ owner, page }) => {
      const again = page.getByRole("link", { name: "Reload" });
      await stage(owner.context, "lose", { file });
      await page.goto(`${SITE}/chat?from=mail`);
      // The first one appears by itself after a while.
      await expect(page.getByText(text)).toBeVisible({ timeout: 20_000 });
      await expect(again).toBeVisible();
      await stage(owner.context, "lose");
      await again.click();
      await expect(page.getByRole("textbox", { name: "Email" })).toBeVisible();
      await expect(again).toHaveCount(0);
    });
  }

  test("a card that can't be loaded leaves its board alone", async ({ owner }) => {
    await owner.run("access.set_addon", { addon: "kanban", enabled: true });
    const board = await owner.run("board.create", { name: "Parts" });
    await owner.run("board.create_card", { board, column: "todo", title: "Oil the hinges" });
    await stage(owner.context, "lose", { file: "part-card" });
    const page = await owner.open(`/board/${board}`);
    const card = view(page).getByRole("link", { name: "Oil the hinges" });
    await card.click();
    await expect(failed(page)).toBeVisible();
    await expect(heading(page)).toHaveText("Parts");
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(view(page).getByRole("region", { name: "Oil the hinges" })).toBeVisible();
    await owner.run("board.delete", { board });
  });

  test("a card is read without what changes it, which can be loaded later", async ({ owner }) => {
    await owner.run("access.set_addon", { addon: "kanban", enabled: true });
    const board = await owner.run("board.create", { name: "Tools" });
    const title = "Oil the hinges";
    const card = await owner.run("board.create_card", { board, column: "todo", title });
    await owner.run("board.update_card", { card, revision: 0, notes: "With the thin oil" });
    await stage(owner.context, "lose", { file: "part-board_tools" });
    const page = await owner.open(`/board/${board}/card/${card}`);
    const sheet = view(page).getByRole("region", { name: title });
    await expect(sheet.getByText("With the thin oil")).toBeVisible();
    await expect(sheet.getByRole("textbox", { name: "Comment on this card" })).toBeVisible();
    await sheet.getByRole("button", { name: "Edit the description" }).click();
    await expect(failed(page)).toBeVisible();
    await stage(owner.context, "lose");
    await sheet.getByRole("button", { name: "Try again" }).click();
    const words = sheet.getByRole("textbox", { name: "Description, with Markdown" });
    await expect(words).toHaveValue("With the thin oil");
    await expect(words).toBeFocused();
    await sheet.getByRole("button", { name: "Discard my changes" }).click();
    await sheet.getByRole("button", { name: "Choose people" }).click();
    const dialog = page.getByRole("dialog", { name: "Who works on this card?" });
    await expect(dialog.getByRole("textbox", { name: "Find by name" })).toBeVisible();
    await owner.run("board.delete", { board });
  });

  test("the page for signing in is a part too", async ({ owner, page }) => {
    await stage(owner.context, "lose", { file: "part-sign_in" });
    await page.goto(SITE);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
    await expect(failed(page)).toBeVisible();
    await stage(owner.context, "lose");
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByRole("textbox", { name: "Email" })).toBeVisible();
  });
});

test("the service worker keeps every part for a page without a connection", async ({
  owner,
}) => {
  const page = await owner.open("/chat");
  await expect(heading(page)).toHaveText("Chat");
  await page.evaluate(() => navigator.serviceWorker.ready);
  await expect
    .poll(() => page.evaluate(() => !!navigator.serviceWorker.controller), { timeout: 30_000 })
    .toBe(true);
  await stage(owner.context, "lose", { file: "/assets/" });
  await page.goto("/settings");
  await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
});
