// What is loaded after the first screen.
import { SITE, expect, heading, stage, test, view } from "./people.mjs";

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
    expect(await loaded(page)).toEqual([]);
    await expect
      .poll(async () => (await loaded(page)).sort())
      .toEqual(expect.arrayContaining(["admin", "people", "settings", "sign_in"]));
    // Now the files can be gone.
    await stage(owner.context, "lose", { file: "part-" });
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
    await expect(heading(page)).toBeFocused();
    await expect(page).toHaveTitle("Settings · Aulora");
  });

  test("a part that can't be loaded says so, and can be tried again", async ({ owner }) => {
    await stage(owner.context, "lose", { file: "part-" });
    const page = await owner.open("/chat");
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(heading(page)).toHaveText("Settings");
    await expect(failed(page)).toBeVisible();
    await expect(view(page).getByRole("button", { name: "Reload" })).toBeVisible();
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(failed(page)).toBeVisible();
    // The rest of the client goes on.
    await rail(page).getByRole("link", { name: /^Chat/ }).click();
    await expect(heading(page)).toHaveText("Chat");
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
    await expect(failed(page)).toHaveCount(0);
    await expect(heading(page)).toBeFocused();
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
